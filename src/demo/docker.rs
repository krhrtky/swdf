use super::*;
use crate::{github::local_commit, runner};
use std::{env, process::Command, thread, time::Duration};

fn docker(args: &[&str]) -> Result<String> {
    let out = runner::subprocess(Command::new("docker").args(args), None, 20, 1024 * 1024)?;
    ensure!(
        out.status.success(),
        "docker failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn check_sandbox(runtime: &Value) -> Result<()> {
    ensure!(
        env::var("SWDF_FIXTURE_CANARY")? == "fixture-marker",
        "missing canary"
    );
    let source = "export function probe() { return typeof process === 'undefined' && typeof require === 'undefined' && typeof fetch === 'undefined'; }";
    let calls = [json!({"method":"probe","args":[]})];
    let limits = json!({"idle":10,"cpuSeconds":2,"memoryMiB":128});
    ensure!(
        runner::observe(runtime, source, &calls, &limits)? == json!([true]),
        "isolation"
    );
    let looping = "export function probe() {while (true) {}}";
    thread::scope(|scope| -> Result<()> {
        let busy = scope.spawn(|| runner::observe(runtime, looping, &calls, &limits));
        let image = runtime["runnerImage"].as_str().context("IMAGE")?;
        let mut inspected = false;
        while !busy.is_finished() {
            let ids = docker(&[
                "ps",
                "-q",
                "--filter",
                &format!("ancestor={image}"),
                "--filter",
                "name=^/swdf-",
            ])?;
            for id in ids.lines() {
                let info: Value = serde_json::from_str(&docker(&["container", "inspect", id])?)?;
                let config = &info[0]["Config"];
                if config["Image"] != image || config["Cmd"] != json!(["execute"]) {
                    continue;
                }
                let host = &info[0]["HostConfig"];
                ensure!(
                    config["User"] == "65534:65534"
                        && host["NetworkMode"] == "none"
                        && host["ReadonlyRootfs"] == true
                        && host["Memory"] == 128 * 1024 * 1024
                        && host["MemorySwap"] == host["Memory"]
                        && host["Tmpfs"]["/tmp"]
                            .as_str()
                            .is_some_and(|s| s.contains("noexec"))
                        && host["CapDrop"] == json!(["ALL"])
                        && host["PidsLimit"] == 64
                        && host["Binds"].as_array().is_none_or(Vec::is_empty)
                        && host["Ulimits"].as_array().is_some_and(|rows| rows
                            .iter()
                            .any(|r| r["Name"] == "cpu" && r["Hard"] == 2))
                        && !config["Env"].to_string().contains("SWDF_FIXTURE_CANARY"),
                    "container permissions"
                );
                inspected = true;
            }
            if inspected {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let error = busy.join().expect("runner thread").unwrap_err();
        ensure!(
            inspected && error.to_string() == "EXECUTION",
            "CPU cap: {error}, inspected={inspected}"
        );
        Ok(())
    })?;
    let deadline = json!({"idle":1, "cpuSeconds":10, "memoryMiB":128});
    ensure!(
        runner::observe(runtime, looping, &calls, &deadline)
            .unwrap_err()
            .to_string()
            == "TIMEOUT",
        "wall-clock cap"
    );
    Ok(())
}

#[test]
#[ignore = "Requires dedicated Docker images and an isolated model proxy"]
fn docker_cli() -> Result<()> {
    let mut fixture = Simulation::load(true)?;
    let runtime = &mut fixture.config["runtime"];
    let network = env::var("SWDF_TEST_NETWORK")?;
    runtime["runnerImage"] = env::var("SWDF_RUNNER_IMAGE")?.into();
    runtime["agentImage"] = env::var("SWDF_AGENT_IMAGE")?.into();
    runtime["network"] = network.clone().into();
    runtime["model"] = "swdf-test".into();
    runner::validate_runtime(runtime)?;
    let net: Value = serde_json::from_str(&docker(&["network", "inspect", &network])?)?;
    ensure!(
        net[0]["Internal"] == true
            && net[0]["Id"] == network
            && net[0]["Containers"]
                .as_object()
                .is_some_and(|c| c.is_empty()),
        "internal network"
    );
    check_sandbox(runtime)?;
    let key = key_of(&fixture.order);
    let cap = &runtime["cap"];
    let reservation = digest(&json!([
        key,
        digest(&fixture.order),
        1,
        runtime["model"],
        cap
    ]));
    let token = format!("swdf-{reservation}-{cap}");
    let proxy = docker(&[
        "run",
        "--detach",
        "--read-only",
        "--network",
        &network,
        "--name",
        "swdf-model",
        "--label",
        &format!("swdf-test={network}"),
        "--user",
        "65534:65534",
        "--cap-drop=ALL",
        "--pull=never",
        "--entrypoint=python3",
        &env::var("SWDF_PROXY_IMAGE")?,
        "-I",
        "-B",
        "-c",
        include_str!("../../test/docker/proxy.py"),
        &token,
        &fixture.answers[1].to_string(),
    ])?;
    for _ in 0..50 {
        if docker(&["logs", &proxy])? == "ready" {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    ensure!(docker(&["logs", &proxy])? == "ready", "proxy startup");
    fixture.config["profile"]["agentLimits"] = json!({"idle":45,"cpuSeconds":20,"memoryMiB":512});
    let fixture = Rc::new(fixture);
    let factory = fixture.start()?;
    let response = factory
        .client()
        .submit("demo", &fixture.order.to_string())?;
    let job = factory.client().audit(
        "demo",
        &key,
        response["auditRef"].as_str().context("AUDIT")?,
    )?;
    let logs = docker(&["logs", &proxy])?;
    ensure!(
        job["phase"] == "MERGED" && job["attempt"] == 1 && logs == "ready\naccepted",
        "phase={}, reason={}, attempts={}, proxy={logs}",
        job["phase"],
        job["reason"],
        job["attempt"]
    );
    let merge = local_commit(
        &factory.candidate.repo,
        job["merge"].as_str().context("MERGE")?,
    )?;
    assert_eq!(
        merge["parents"],
        json!([fixture.order["base"], job["candidate"]["head"]])
    );
    assert_eq!(merge["tree"], job["candidate"]["tree"]);
    let observation = factory
        .ledger
        .get("proof", job["proofRef"].as_str().context("PROOF")?)?;
    let proof = &observation["proof"];
    assert_eq!(proof["positiveControl"], "PASS");
    let checks = proof["reports"].as_array().context("REPORTS")?;
    assert!(checks.iter().all(|r| r["result"] == "PASS"));
    let measured: usize = checks
        .iter()
        .filter(|r| r["id"] != "static" && r["id"] != "control")
        .map(|r| r["ran"].as_array().expect("reported cases").len())
        .sum();
    assert_eq!(measured, 221);
    let mutations = proof["mutations"].as_array().context("MUTATIONS")?;
    assert_eq!(mutations.len(), 3);
    assert!(mutations.iter().all(|r| r["outcome"] == "KILLED"));
    println!("One fixed model response, two files, three detected mutations and one local merge.");
    Ok(())
}
