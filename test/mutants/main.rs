#[path = "../tlc/trace.rs"]
mod trace;

use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::HashSet,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use swdf::{digest, valid};

include!(concat!(env!("OUT_DIR"), "/variants.rs"));

fn inventory(log: &str) -> Result<()> {
    let mut passed = HashSet::new();
    let mut ignored = Vec::new();
    for (name, result) in log
        .lines()
        .filter_map(|line| line.strip_prefix("test ")?.split_once(" ... "))
    {
        if result.starts_with("ignored") {
            ignored.push(name);
        } else {
            ensure!(
                result == "ok" && passed.insert(name),
                "unexpected or duplicate test {name}: {result}"
            );
        }
    }
    ensure!(
        ignored == ["demo::docker::docker_cli"],
        "unexpected exclusions: {ignored:?}"
    );
    for name in [
        "ordinary_worker_explores_an_unrelated_rust_package_without_remote_access",
        "rust_worker_prioritizes_a_failed_acceptance_goal_over_clippy",
        "autonomy::development::execution::an_order_must_be_ready_before_admission_and_expiry_settles_only_once",
        "standalone_binary_needs_only_git_for_both_local_workflows",
        "typescript_profiles_reject_apply_and_require_a_host_for_delegation",
        "watch::self_measurement_tracks_every_probe_and_preserves_expected_rejections",
        "watch::recording_is_opt_in_and_preserves_worker_output_even_if_storage_is_unsafe",
        "watch::tests::rejects_missing_exit_and_truncation_or_replacement",
    ] {
        ensure!(passed.contains(name), "missing runtime exercise {name}");
    }
    ensure!(
        passed.len() == 193,
        "expected 193 runtime tests, found {}",
        passed.len()
    );
    let coverage: HashSet<_> = passed
        .iter()
        .flat_map(|name| name.split([':', '_']))
        .collect();
    for i in 1..=66 {
        ensure!(
            coverage.contains(format!("a{i:02}").as_str()),
            "missing runtime exercise A{i:02}"
        );
    }
    println!(
        "{} runtime tests passed, A01-A66 represented locally",
        passed.len()
    );
    Ok(())
}

fn raw_order(program: &Path) -> Result<()> {
    let fixture: Value = serde_json::from_str(include_str!("../../spec/example.json"))?;
    let order = &fixture["order"];
    let run = |input: &[u8]| -> Result<_> {
        let mut child = Command::new(program)
            .arg("order")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(input)?;
        Ok(child.wait_with_output()?)
    };
    let good = order.to_string();
    let output = run(good.as_bytes())?;
    ensure!(output.status.success(), "valid order rejected");
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout)?, *order);
    let mut extra = order.clone();
    extra["verified"] = true.into();
    let mut invalid = vec![
        b"null".to_vec(),
        vec![0x80],
        good.as_bytes()[..good.len() - 1].to_vec(),
        extra.to_string().into_bytes(),
    ];
    for (from, to) in [
        (r#""repo""#, r#""r\u0065po":55,"repo""#),
        (r#""id""#, r#""id":"other","id""#),
        ("101", "1e999"),
        ("101", "9007199254740992"),
        ("101", "101.0000000000000001"),
        ("101", r#""101""#),
        ("PAGER", r"\ud800"),
        ("一覧", r"\udc01"),
        ("main", "HEAD"),
    ] {
        let bad = good.replacen(from, to, 1);
        assert_ne!(bad, good);
        invalid.push(bad.into_bytes());
    }
    for bad in invalid {
        let result = run(&bad)?;
        ensure!(
            result.status.code() == Some(1) && result.stdout.is_empty(),
            "invalid order accepted or crashed: {bad:?}"
        );
    }
    assert_eq!(
        swdf::decide("parseOrder", std::slice::from_ref(order)).unwrap(),
        Value::Null
    );
    println!("A02 raw orders passed");
    Ok(())
}

fn wrong_parent() -> Result<()> {
    let path =
        PathBuf::from(env::var_os("SWDF_TRACE_DIR").context("SWDF_TRACE_DIR")?).join("parent.json");
    let row: Value = serde_json::from_reader(fs::File::open(path)?)?;
    let args = [row["order"].clone(), row["candidate"].clone()];
    let parents = args[1]["parents"].as_array().context("missing parents")?;
    assert_eq!(parents.len(), 1);
    assert_ne!(parents[0], args[0]["base"]);
    assert_eq!(swdf::call("checkParent", &args)?, "PARENT");
    assert_eq!(mutated(4, "checkParent", &args), Value::Null);
    println!("A17 M04 accepted the wrong parent rejected by the Git inspection");
    Ok(())
}

fn production(op: &str, args: &[Value]) -> Value {
    swdf::decide(op, args).unwrap()
}

#[cfg_attr(test, test)]
fn production_decisions() {
    swdf_spec::verify(production, production, mutated);
}

fn main() -> Result<()> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args == ["--baseline"] {
        swdf_spec::verify_baseline(production, production);
        return Ok(());
    }
    let [log, program] = args.as_slice() else {
        anyhow::bail!("usage: swdf-mutants --baseline | <runtime.log> <swdf>");
    };
    inventory(&fs::read_to_string(log)?)?;
    production_decisions();
    raw_order(Path::new(program))?;
    wrong_parent()?;
    trace::repair()?;
    trace::concurrent()?;
    trace::lost()?;
    trace::individual()?;
    println!("A16 repair, concurrency and lost-response traces passed");
    Ok(())
}
