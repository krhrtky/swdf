use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use swdf_spec::digest;

const TLC_HASH: &str = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88";

fn trace(name: &str) -> Result<Vec<Value>> {
    let path = PathBuf::from(env::var_os("SWDF_TRACE_DIR").context("SWDF_TRACE_DIR")?)
        .join(format!("{name}.json"));
    Ok(serde_json::from_reader(
        fs::File::open(&path).with_context(|| path.display().to_string())?,
    )?)
}

fn id(value: &Value) -> &str {
    let name = value.as_str().expect("TLC identifier");
    assert!(
        !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    );
    name
}

fn count(value: &Value) -> u64 {
    let n = value.as_u64().expect("positive count");
    assert!((1..=9_007_199_254_740_991).contains(&n));
    n
}

fn boolean(value: bool) -> &'static str {
    if value { "TRUE" } else { "FALSE" }
}

fn confirms(row: &Value) -> bool {
    row["event"] == "RESPONSE"
        && matches!(
            row["evidence"]["response"]["code"].as_u64(),
            Some(200 | 201)
        )
}

fn publish(success: &Value, phase: &Value) -> String {
    let candidate = &success["candidate"];
    let proof = &success["evidence"];
    let parents = candidate["parents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parent| {
            if parent == &success["order"]["base"] {
                r#""base""#
            } else {
                r#""other""#
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut fields = vec![
        "Publish".to_owned(),
        format!("phase' = {:?}", id(phase)),
        format!("proof'.parents = <<{parents}>>"),
        format!("proof'.attemptId = {}", count(&candidate["attempt"])),
        format!(
            "proof'.normal = {}",
            boolean(proof["positiveControl"] == "PASS")
        ),
    ];
    for mutation in proof["mutations"].as_array().unwrap() {
        let result = if mutation["outcome"] == "KILLED" {
            "detected"
        } else {
            "unknown"
        };
        fields.push(format!(
            "proof'.results[{:?}] = {result:?}",
            id(&mutation["id"])
        ));
    }
    fields.join(r" /\ ")
}

#[derive(Debug)]
struct Replay {
    name: &'static str,
    steps: Vec<String>,
    config: String,
}

fn project(rows: &[Value], model: &Path) -> Result<[Replay; 2]> {
    let mut factory = Vec::new();
    let mut certification =
        Vec::from(["BeginQualification", "Grant", "Tick", "Report"].map(String::from));
    let mut checks = Vec::from(["static", "regression", "runtime", "control"].map(String::from));
    for ac in rows[0]["order"]["criteria"].as_array().unwrap() {
        let criterion = id(&ac["id"]);
        checks.extend([
            format!("public-{criterion}"),
            format!("private-{criterion}"),
        ]);
    }
    let mut verified = rows.iter().filter(|r| r["event"] == "VERIFIED");
    let success = verified.next().context("missing verification")?;
    ensure!(verified.next().is_none(), "repeated verification");
    let proof = &success["evidence"];
    let mutants: Vec<_> = proof["mutations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| id(&m["id"]))
        .collect();
    assert!(!mutants.is_empty());
    assert_eq!(mutants.len(), mutants.iter().collect::<HashSet<_>>().len());

    let acknowledged: HashSet<_> = rows
        .iter()
        .filter(|r| confirms(r))
        .map(|r| id(&r["evidence"]["kind"]))
        .collect();
    for row in rows {
        let event = id(&row["event"]);
        let e = &row["evidence"];
        let phase = id(&row["phase"]);
        let attempt = &row["attempt"];
        if confirms(row) || (event == "OBSERVE" && !acknowledged.contains(id(&e["kind"]))) {
            certification.push(format!(r"Apply /\ Writes[applied'] = {:?}", id(&e["kind"])));
            if e["kind"] == "merge" {
                factory.push("Apply".to_owned());
            }
        }
        match event {
            "ADMIT" | "FREEZE" | "TAKEOVER" | "RESPONSE" => {}
            "RESERVE" => {
                if count(attempt) > 1 {
                    factory.push(format!(r"Repair /\ attempt' = {attempt}"));
                }
            }
            "VERIFIED" => {
                for check in proof["reports"].as_array().unwrap() {
                    assert!(checks.iter().any(|c| c == id(check)));
                    factory.push(format!("Report({check}, {})", count(attempt)));
                }
            }
            "ISSUE" => {
                assert_eq!(e["kind"], row["pending"]);
                let kind = id(&e["kind"]);
                let valid = boolean(e["valid"] == true);
                certification.push("Read".to_owned());
                certification.push(format!(r"Issue /\ Writes[sent'] = {kind:?} /\ {valid}"));
                if kind == "merge" {
                    let readers = count(&e["readers"]);
                    assert!(readers <= 2);
                    factory.extend(
                        ["a", "b"]
                            .into_iter()
                            .take(readers as usize)
                            .map(|w| format!("Read({w:?})")),
                    );
                    factory.push(format!(
                        r#"Issue("a") /\ phase' = {phase:?} /\ attempt' = {}"#,
                        count(attempt)
                    ));
                }
            }
            "TIMEOUT" => {
                assert_eq!(e["state"], "UNKNOWN");
                if e["kind"] == "merge" && row["from"] != "UNKNOWN" {
                    factory.push(format!(r"Timeout /\ phase' = {phase:?}"));
                }
            }
            "OBSERVE" => {
                assert_eq!(e["state"], "APPLIED");
                let kind = id(&e["kind"]);
                certification.push(format!(r"Observe /\ Writes[observed'] = {kind:?}"));
                match kind {
                    "publishStatus" => factory.push(publish(success, &row["phase"])),
                    "merge" => factory.push(format!(r"Observe /\ phase' = {phase:?}")),
                    _ => {}
                }
            }
            _ => bail!("unmapped audit event {event}"),
        }
    }
    let config = fs::read_to_string(model.join("MCFactory.cfg"))?
        .replace(
            r#"{"publicTest", "hiddenTest"}"#,
            &format!(r#"{{"{}"}}"#, checks.join("\", \"")),
        )
        .replace(
            r#"{"wrongParent", "staleReceipt"}"#,
            &format!(r#"{{"{}"}}"#, mutants.join("\", \"")),
        );
    Ok([
        Replay {
            name: "MCFactory",
            steps: factory,
            config,
        },
        Replay {
            name: "MCCertification",
            steps: certification,
            config: fs::read_to_string(model.join("MCCertification.cfg"))?,
        },
    ])
}

fn check_model(dir: &Path, replay: &Replay) -> Result<()> {
    let name = replay.name;
    let steps = replay.steps.len();
    let initial = match name {
        "MCReadiness" => r#"route = "individual" /\ facts = {"base"}"#,
        "MCAutonomy" => r#"route = "individual""#,
        _ => "TRUE",
    };
    let recorded = replay
        .steps
        .iter()
        .enumerate()
        .map(|(i, op)| format!(r"    \/ /\ cursor = {i} /\ {op}"))
        .collect::<Vec<_>>()
        .join("\n");
    let source = format!(
        r"---- MODULE Replay ----
EXTENDS {name}
VARIABLE cursor
ReplayVars == <<vars, cursor>>
ReplayInit == init /\ {initial} /\ cursor = 0
Recorded ==
{recorded}
ReplayNext ==
    \/ /\ Recorded /\ step /\ cursor' = cursor + 1
    \/ /\ cursor = {steps} /\ UNCHANGED ReplayVars
====
"
    );
    fs::write(dir.join("Replay.tla"), source)?;
    let checks = replay
        .config
        .strip_prefix("INIT init\nNEXT step\n")
        .context("unexpected Quint entry points")?;
    fs::write(
        dir.join("Replay.cfg"),
        format!("INIT ReplayInit\nNEXT ReplayNext\n{checks}"),
    )?;
    let log_file = dir.join("tlc.log");
    let mut child = Command::new("java")
        .current_dir(dir)
        .arg("-XX:+UseParallelGC")
        .arg(format!("-Djava.io.tmpdir={}", dir.display()))
        .args([
            "-cp",
            "tla2tools.jar",
            "tlc2.TLC",
            "-workers",
            "1",
            "-config",
            "Replay.cfg",
            "Replay.tla",
        ])
        .stdout(fs::File::create(&log_file)?)
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(120);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            bail!("{name} exceeded 120 seconds");
        }
        thread::sleep(Duration::from_millis(25));
    };
    let log = fs::read_to_string(log_file)?;
    if status.code() == Some(11) && log.contains("Error: Deadlock reached.") {
        let cursor = Regex::new(r"cursor = (\d+)")?
            .captures_iter(&log)
            .last()
            .context("missing cursor")?[1]
            .parse::<usize>()?;
        let step = replay.steps.get(cursor).context("cursor outside replay")?;
        bail!("{name} rejected trace: deadlock before {step}");
    }
    let states = Regex::new(&format!(
        r"\b{} distinct states found, 0 states left on queue\.",
        steps + 1
    ))?;
    ensure!(
        status.success()
            && log.contains("Running breadth-first search")
            && log.contains("Model checking completed. No error has been found.")
            && states.is_match(&log)
            && !log.contains("Error:"),
        "{name} replay failed ({status})\n{log}"
    );
    Ok(())
}

fn verify_chain(rows: &[Value]) {
    assert_eq!(rows[0]["event"], "ADMIT");
    assert_eq!(rows.last().unwrap()["phase"], "MERGED");
    let order = &rows[0]["order"];
    let order_digest = digest(order);
    let mut previous = &Value::Null;
    let mut hash = Value::Null;
    let mut done = Vec::new();
    let (mut owner, mut attempt) = (1_u64, 0_u64);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["version"], i + 1);
        assert_eq!(row.get("from"), Some(&previous["phase"]));
        assert_eq!(row.get("previous"), Some(&hash));
        assert_eq!(row["orderDigest"], order_digest);
        assert_eq!(&row["order"], order);
        owner += u64::from(row["event"] == "TAKEOVER");
        attempt += u64::from(row["event"] == "RESERVE");
        assert_eq!(row["owner"], owner);
        assert_eq!(row["attempt"], attempt);
        if !previous["proofRef"].is_null() {
            assert_eq!(row["candidate"], previous["candidate"]);
            assert_eq!(row["proofRef"], previous["proofRef"]);
        }
        if matches!(
            row["event"].as_str(),
            Some("RESPONSE" | "TIMEOUT" | "OBSERVE")
        ) {
            assert_eq!(row["evidence"]["kind"], previous["pending"]);
        }
        if row["event"] == "OBSERVE" {
            done.push(row["evidence"]["kind"].clone());
        }
        assert_eq!(row["done"].as_array(), Some(&done));
        hash = Value::String(digest(row));
        previous = row;
    }
}

fn run_replays(traces: &[Replay]) -> Result<()> {
    let jar = fs::read(env::var_os("TLA2TOOLS_JAR").context("TLA2TOOLS_JAR")?)?;
    ensure!(
        format!("{:x}", Sha256::digest(&jar)) == TLC_HASH,
        "unexpected TLC jar"
    );
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("tla2tools.jar"), jar)?;

    let generated = PathBuf::from(env::var_os("SWDF_MODEL_DIR").context("SWDF_MODEL_DIR")?);
    for module in traces
        .iter()
        .map(|r| r.name)
        .chain(["Apalache", "Variants"])
    {
        let file = format!("{module}.tla");
        fs::copy(generated.join(&file), dir.path().join(file))?;
    }
    for trace in traces {
        check_model(dir.path(), trace)?;
    }
    Ok(())
}

fn replay(rows: &[Value]) -> Result<[Replay; 2]> {
    let traces = project(rows, &model_dir())?;
    run_replays(&traces)?;
    verify_chain(rows);
    Ok(traces)
}

pub fn repair() -> Result<()> {
    let mut rows = trace("repair")?;
    let [factory, cert] = replay(&rows)?;
    assert!(factory.steps.iter().any(|s| s.starts_with("Repair")));
    assert_eq!(
        cert.steps
            .iter()
            .filter(|s| s.starts_with("Observe"))
            .count(),
        4
    );
    let n = rows.len();
    assert_eq!(rows[n - 2]["event"], "RESPONSE");
    rows.swap(n - 2, n - 1);
    let error = replay(&rows).unwrap_err();
    ensure!(
        error
            .to_string()
            .starts_with("MCFactory rejected trace: deadlock before Observe"),
        "{error}"
    );
    Ok(())
}

pub fn concurrent() -> Result<()> {
    let [factory, _] = replay(&trace("concurrent")?)?;
    assert!(factory.steps.iter().any(|s| s == r#"Read("b")"#));
    assert_eq!(
        factory
            .steps
            .iter()
            .filter(|s| s.starts_with("Issue"))
            .count(),
        1
    );
    Ok(())
}

pub fn lost() -> Result<()> {
    let [factory, _] = replay(&trace("lost")?)?;
    assert!(factory.steps.iter().any(|s| s.starts_with("Timeout")));
    Ok(())
}

fn model_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/Factory.model")
}

fn individual_replay(name: &'static str, steps: Vec<String>) -> Result<Replay> {
    let config = fs::read_to_string(model_dir().join(format!("{name}.cfg")))?;
    Ok(Replay {
        name,
        steps,
        config,
    })
}

fn inspect(row: &Value) -> Result<String> {
    let action = &row["nextAction"];
    let reasons = row["diagnostics"]
        .as_array()
        .context("diagnostics")?
        .iter()
        .map(|d| format!("{:?}", id(&d["code"])))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        r#"Inspect /\ DisplayStage' = {:?} /\ Status' = {:?} /\ NextAction' = <<{:?}, {:?}, {:?}>> /\ Diagnostics' = {{{reasons}}} /\ CanRequestApproval' = {} /\ CanAdmit' = {}"#,
        id(&row["stage"]),
        id(&row["status"]),
        id(&action["code"]),
        id(&action["actor"]),
        id(&action["trigger"]),
        boolean(
            row["canRequestApproval"]
                .as_bool()
                .context("canRequestApproval")?
        ),
        boolean(row["canAdmit"].as_bool().context("canAdmit")?)
    ))
}

fn individual_steps(history: &[Value], observed: &Value, rows: &[Value]) -> Result<Vec<String>> {
    let mut steps = Vec::new();
    let mut writes = ["createRef", "createPR", "publishStatus", "merge"].into_iter();
    let events = [
        "ADMIT", "RESERVE", "FREEZE", "RESERVE", "FREEZE", "VERIFIED",
    ]
    .into_iter()
    .chain(
        writes
            .clone()
            .flat_map(|_| ["ISSUE", "RESPONSE", "OBSERVE"]),
    );
    ensure!(
        rows.iter().map(|row| id(&row["event"])).eq(events),
        "missing repair or publication event"
    );
    for row in rows {
        let e = &row["evidence"];
        let attempt = &row["attempt"];
        match id(&row["event"]) {
            "ADMIT" => ensure!(
                row["version"] == 1 && row["phase"] == "ADMITTED" && row["cost"] == 0,
                "admission"
            ),
            "RESERVE" => {
                if *attempt == 1 {
                    ensure!(
                        e["preflight"]["red"]["result"] == "FAIL"
                            && e["preflight"]["base"] == row["order"]["base"],
                        "preflight"
                    );
                    steps.push(r"Preflight /\ checked'".into());
                } else {
                    ensure!(
                        e["failedProof"].is_string() && row["nextAction"]["code"] == "REPAIR",
                        "unjustified repair"
                    );
                    steps.push(r#"Verify /\ verdict' = "REPAIRABLE""#.into());
                }
                ensure!(
                    count(&e["cap"]).checked_mul(count(attempt)) == row["cost"].as_u64(),
                    "cost"
                );
                steps.push(format!(r"Reserve /\ cost' = {attempt}"));
            }
            "FREEZE" => ensure!(row["candidate"]["attempt"] == *attempt, "candidate"),
            "VERIFIED" => {
                ensure!(e["positiveControl"] == "PASS", "control");
                steps.push(r#"Verify /\ verdict' = "PASS""#.into());
            }
            "ISSUE" => {
                let kind = writes.next().context("extra issue")?;
                ensure!(
                    e["kind"] == kind && row["pending"] == kind && e["valid"] == true,
                    "issue"
                );
                if kind == "merge" {
                    steps.push(r#"SubmitMerge /\ writes' = 1 /\ NextAction' = "RECONCILE""#.into());
                }
            }
            "RESPONSE" => ensure!(confirms(row), "response"),
            "OBSERVE" => {
                ensure!(e["state"] == "APPLIED", "unconfirmed write");
                if e["kind"] == "merge" {
                    let waiting = history.last().context("missing observation plan")?;
                    steps.push(format!(
                        r#"Query /\ phase' = {:?} /\ outcome' = {:?} /\ NextAction' = {:?}"#,
                        id(&row["phase"]),
                        id(&waiting["outcome"]),
                        id(&waiting["nextAction"]["code"])
                    ));
                }
            }
            event => bail!("unmapped individual event {event}"),
        }
    }
    ensure!(
        writes.next().is_none()
            && rows.last().unwrap()["done"]
                == serde_json::json!(["createRef", "createPR", "publishStatus", "merge"]),
        "missing operations"
    );
    steps.push(format!(
        r#"Report /\ outcome' = {:?} /\ NextAction' = {:?} /\ reports' = {{"MET"}}"#,
        id(&observed["outcome"]),
        id(&observed["nextAction"]["code"])
    ));
    Ok(steps)
}

pub fn individual() -> Result<()> {
    let trace = trace("individual")?;
    let [history, requests, ready, queue, audit, observed] = trace.as_slice() else {
        bail!("individual trace shape");
    };
    let history = history.as_array().context("diagnosis history")?;
    let [
        missing,
        unknown,
        adopted,
        eligible,
        pending,
        authorised,
        waiting,
    ] = history.as_slice()
    else {
        bail!("missing readiness transition");
    };
    let [sent, registered] = requests.as_array().context("requests")?.as_slice() else {
        bail!("expected one request and one approval");
    };
    let [queued] = queue.as_array().context("queue")?.as_slice() else {
        bail!("expected one queue entry")
    };
    let rows = audit.as_array().context("job history")?;
    let job = rows.first().context("missing ADMIT")?;
    verify_chain(rows);
    let data = &sent["data"];
    let key = swdf::key_of(&job["order"]);
    let reference = digest(data);
    let order_digest = digest(&job["order"]);
    ensure!(
        sent["state"] == "PENDING"
            && registered["state"] == "APPROVED"
            && sent["reference"] == reference
            && registered["reference"] == reference
            && ready["approval"] == reference
            && queued["approval"] == reference
            && data["start"] == "onApproval"
            && data["type"] == "approval"
            && data["order"] == job["order"]
            && data["plan"]["epoch"] == job["epoch"]
            && data["plan"]["orderDigest"] == order_digest
            && ready["orderDigest"] == order_digest
            && queued["key"] == key
            && job["id"] == key
            && job["approvalSource"] == "individual"
            && count(&job["at"]) < count(&data["expiresAt"])
            && sent["reproduction"] == digest(&rows[1]["evidence"]["preflight"]),
        "approval and admission disagree"
    );
    ensure!(
        missing["diagnostics"][0]["code"] == "ORDER_REQUIRED"
            && missing["nextAction"]["code"] == "ADD_ORDER"
            && unknown["draftRef"].is_string()
            && history
                .iter()
                .all(|r| r["source"] == "individual" && r["proposal"] == missing["proposal"])
            && history[1..]
                .iter()
                .all(|r| r["orderDigest"] == order_digest && r["draftRef"] == unknown["draftRef"]),
        "proposal revision changed"
    );
    let last = rows.last().unwrap();
    ensure!(
        [waiting, observed].iter().all(|r| r["key"] == key
            && r["stage"] == "OUTCOME"
            && r["phase"] == "MERGED"
            && r["auditRef"] == digest(last)
            && r["orderDigest"] == order_digest)
            && waiting["status"] == "WAIT"
            && observed["status"] == "CLOSED"
            && observed["outcome"] == "OBSERVED"
            && waiting["observation"] == observed["observation"]
            && waiting["nextAction"]["nextAt"] == observed["observation"]["deadline"],
        "missing post-merge observation"
    );
    let diagnosis = individual_replay(
        "MCReadiness",
        vec![
            inspect(unknown)?,
            "Revise".into(),
            inspect(adopted)?,
            "Adopt".into(),
            inspect(eligible)?,
            "Request".into(),
            inspect(pending)?,
            "Approve".into(),
            inspect(authorised)?,
        ],
    )?;
    let admission = individual_replay(
        "MCAdmission",
        vec![
            "Adopt".into(),
            "Request".into(),
            r#"Register("auto") /\ ticket'.queued"#.into(),
            "Tick".into(),
            r#"Read("a")"#.into(),
            r#"Admit("a") /\ admitted' = 1"#.into(),
        ],
    )?;
    let execution = individual_replay("MCAutonomy", individual_steps(history, observed, rows)?)?;
    let mut traces = [diagnosis, admission, execution];
    run_replays(&traces)?;
    let admission = &mut traces[1];
    admission.steps.remove(2);
    let error = run_replays(std::slice::from_ref(admission)).unwrap_err();
    ensure!(
        error
            .to_string()
            .starts_with("MCAdmission rejected trace: deadlock before Read"),
        "{error}"
    );
    println!("A59 individual diagnosis, automatic admission and observed outcome replayed");
    Ok(())
}
