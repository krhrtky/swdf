use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const GATE: &str = "src/contract.rs";
const ASSESSMENT: &str = "src/assessment.rs";
const RUNS: &str = "src/assessment/runs.rs";

struct Mutation {
    id: &'static str,
    file: &'static str,
    cases: &'static str,
    expected: &'static str,
    actual: &'static str,
    before: &'static str,
    after: &'static str,
}

const fn change(
    id: &'static str,
    file: &'static str,
    cases: &'static str,
    expected: &'static str,
    actual: &'static str,
    before: &'static str,
    after: &'static str,
) -> Mutation {
    Mutation {
        id,
        file,
        cases,
        expected,
        actual,
        before,
        after,
    }
}

#[rustfmt::skip]
const MUTATIONS: [Mutation; 42] = [
    change("M01", GATE, "G29", "REF", "ALLOW_INTENT",
        r#"["head", "tree", "pr"]"#, r#"["tree", "pr"]"#),
    change("M02", GATE, "G24", "GUARD", "ALLOW_INTENT",
        r#"live["policyDigest"] != plan["policyDigest"]"#, "false"),
    change("M03", GATE, "G33,G44", "RECEIPT", "ALLOW_INTENT",
        r#"live["receiptDigest"] != receipt_digest(proof)"#, "false"),
    change("M04", GATE, "G36", "PARENT", "ALLOW_INTENT",
        r#"candidate["parents"] != json!([order["base"]])"#, r#"candidate["parents"].as_array().unwrap().len()!=1"#),
    change("M05", GATE, "G37", "CAPABILITY", "ALLOW_INTENT",
        r#"proof["positiveControl"] == "PASS""#, "true"),
    change("M06", GATE, "G38", "CAPABILITY", "ALLOW_INTENT",
        r#"m["outcome"] == "KILLED""#, "true"),
    change("M07", GATE, "G39", "CAPABILITY", "ALLOW_INTENT",
        r#"expected.get(id) == Some(&m["detectedBy"])"#, "true"),
    change("M08", GATE, "G40", "CAPABILITY", "ALLOW_INTENT",
        "actual.len() == expected.len()", "true"),
    change("M09", GATE, "G42", "STALE", "ALLOW_INTENT",
        r#"live["inputs"] != plan["inputs"]"#, "false"),
    change("M10", GATE, "G43", "STALE", "ALLOW_INTENT",
        r#"live["epoch"] != plan["epoch"]"#, "false"),
    change("M11", GATE, "G15", "BINDING", "ALLOW_INTENT",
        r#"proof["verified"] != true"#, "false"),
    change("M12", GATE, "G30", "GUARD", "ALLOW_INTENT",
        r#""unspent","#, ""),
    change("M13", GATE, "G46", "QUALIFICATION", "ALLOW_INTENT",
        r#"now < q["expiresAt"].as_u64().unwrap()"#, r#"now <= q["expiresAt"].as_u64().unwrap()"#),
    change("M14", GATE, "G47", "QUALIFICATION", "ALLOW_INTENT",
        r#"h["trustedClock"] == true"#, "true"),
    change("M15", GATE, "G48", "QUALIFICATION", "ALLOW_INTENT",
        r#"h["generation"] == q["generation"]"#, "true"),
    change("M16", GATE, "G49", "QUALIFICATION", "ALLOW_INTENT",
        r#"now - monitor < q["maxGap"]"#, r#"now - monitor <= q["maxGap"]"#),
    change("M17", GATE, "G50", "QUALIFICATION", "ALLOW_INTENT",
        "None => now < deadline", "None => now <= deadline"),
    change("M18", GATE, "G51", "QUALIFICATION", "ALLOW_INTENT",
        r#"run["trigger"] != "SCHEDULED""#, "false"),
    change("M19", GATE, "G52", "QUALIFICATION", "ALLOW_INTENT",
        r#"h["state"] == "HEALTHY""#, r#"(h["state"] == "HEALTHY" || h["state"] == "SUSPENDED")"#),
    change("M20", GATE, "G53", "QUALIFICATION", "ALLOW_INTENT",
        r#"h["changeClass"] == q["changeClass"]"#, "true"),
    change("M21", GATE, "G54", "QUALIFICATION", "ALLOW_INTENT",
        "|| at > now", "|| false"),
    change("M22", GATE, "G51", "QUALIFICATION", "ALLOW_INTENT",
        r#"run["generation"] != qualification["generation"]"#, "false"),
    change("M23", ASSESSMENT, "Q01", "HELD", "PASS",
        "spec == independent && check == independent", "spec == check"),
    change("M24", ASSESSMENT, "Q02", "DEGRADED", "PASS",
        "if reference == observed {", r#"if ["applied","issuer","permission","readback","sha"].iter().all(|k| reference[*k]==observed[*k]) {"#),
    change("M25", ASSESSMENT, "Q03", "HELD", "CONTINUE",
        r#"if below("idle", Some(now - last))"#, "if true"),
    change("M26", RUNS, "Q04", "SUSPENDED", "REVIEW",
        r#"failures.iter().any(|row| row["task"] == "defect")"#, r#"failures.iter().filter(|row| row["task"] == "defect").count() > 1"#),
    change("M27", ASSESSMENT, "Q05", "HELD", "PASS",
        "obligations.is_subset(&required)", "obligations.is_subset(&(&required | &exploratory))"),
    change("M28", ASSESSMENT, "Q06", "SUSPENDED", "REEVALUATE",
        r#"match (&data["missed"], &data["met"])"#, r#"match (&Value::Bool(false), &data["met"])"#),
    change("M29", RUNS, "Q04", "SUSPENDED", "UNKNOWN",
        "if failures.iter().any", "if !incomplete && failures.iter().any"),
    change("M30", ASSESSMENT, "Q07", "ESCALATE", "speed",
        ".filter(|choices| choices.len() == 1)", ""),
    change("M31", ASSESSMENT, "Q08", "true", "false",
        "stack.extend(parents.into_iter().map(|p| (p, false)));", "if node == start { stack.extend(parents.into_iter().map(|p| (p, false))); }"),
    change("M32", ASSESSMENT, "Q09", "REVIEW", "REFER_TO_R01",
        "if adopted == true", "if true"),
    change("M33", ASSESSMENT, "Q10", "HELD", "REVIEW",
        "let ready = missing.is_empty()", "let ready = true"),
    change("M34", ASSESSMENT, "Q11", "INSUFFICIENT", "SUPPORTED",
        r#"|| reference["completed"] != measured["completed"]"#, ""),
    change("M35", ASSESSMENT, "Q12", "HELD", "REVIEW",
        ".all(|round| round_agrees", ".any(|round| round_agrees"),
    change("M36", ASSESSMENT, "Q13", "HELD", "REQUALIFYING",
        r#"if change["approved"] == true"#, "if true"),
    change("M37", ASSESSMENT, "Q11", "INSUFFICIENT", "SUPPORTED",
        r#"quantity(&measured["elapsed"]),"#, r#"quantity(&measured["elapsed"]).or(Some(0.0)),"#),
    change("M38", ASSESSMENT, "Q11", "INSUFFICIENT", "SUPPORTED",
        r#"measured["regression"].as_bool(),"#, r#"measured["regression"].as_bool().or(Some(false)),"#),
    change("M39", RUNS, "Q04", "UNKNOWN", "SUSPENDED",
        r#"&& row["authenticated"] == true"#, ""),
    change("M40", RUNS, "Q04", "UNKNOWN", "SUSPENDED",
        r#"["config", "scope", "generation"]"#, r#"["config","scope"]"#),
    change("M41", RUNS, "Q04", "REVIEW", "UNKNOWN",
        "if previous == row {", "if false {"),
    change("M42", RUNS, "Q04", "UNKNOWN", "REVIEW",
        "METRICS.iter().any(|k| row[*k].as_u64().is_none())", "METRICS[1..].iter().any(|k| row[*k].as_u64().is_none())"),
];

fn copy_sources(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let dest = to.join(entry.file_name());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_sources(&entry.path(), &dest)?;
        } else if kind.is_file() && dest.extension().is_some_and(|e| e == "rs") {
            fs::copy(entry.path(), dest)?;
        }
    }
    Ok(())
}

fn sandbox(root: &Path) -> Result<tempfile::TempDir> {
    let work = tempfile::tempdir()?;
    let dest = work.path();
    for path in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        ".cargo/config.toml",
        "tests/decisions.rs",
        "verification/fixtures/decision-examples.json",
        "domain/application/contract.schema.json",
        "verification/fixtures/example.json",
        "domain/admission/approval.schema.json",
        "verification/fixtures/approval-vector.json",
        "domain/factory/codex-answer.schema.json",
        "verification/fixtures/pager-revision.json",
        "domain/autonomy/autonomy.example.json",
    ] {
        let source = root.join(path);
        ensure!(
            source.symlink_metadata()?.is_file(),
            "unexpected input {path}"
        );
        fs::create_dir_all(dest.join(path).parent().unwrap())?;
        fs::copy(source, dest.join(path))?;
    }
    copy_sources(&root.join("src"), &dest.join("src"))?;
    Ok(work)
}

fn test_decisions(work: &Path, mutant: bool) -> Result<String> {
    let log = work.join("result.log");
    let output = File::create(&log)?;
    let mut child = Command::new(env!("CARGO"))
        .current_dir(work)
        .env("CARGO_TARGET_DIR", work.join("target"))
        .args([
            "test",
            "--quiet",
            "--locked",
            "--offline",
            "--test",
            "decisions",
        ])
        .stdout(output.try_clone()?)
        .stderr(output)
        .spawn()?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(120) {
            child.kill()?;
            child.wait()?;
            bail!("decision tests timed out");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let log = fs::read_to_string(log)?;
    let (code, summary) = if mutant {
        (101, "FAILED. 1 passed; 1 failed")
    } else {
        (0, "ok. 2 passed; 0 failed")
    };
    let counts = format!("test result: {summary}; 0 ignored; 0 measured; 0 filtered out;");
    ensure!(
        status.code() == Some(code) && log.contains(&counts),
        "unexpected test outcome {status}\n{log}"
    );
    Ok(log)
}

fn decision(text: &str) -> Result<String> {
    let value: Value = serde_json::from_str(text)?;
    let result = value.get("decision").unwrap_or(&value);
    match result {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(b.to_string()),
        _ => bail!("missing decision in {text}"),
    }
}

fn verify_failure(mutation: &Mutation, log: &str) -> Result<()> {
    let mut failures = BTreeSet::new();
    for line in log.lines() {
        let Some((case, rest)) = line.split_once(' ') else {
            continue;
        };
        if case.len() != 3 || !case.starts_with(['G', 'Q']) {
            continue;
        }
        let (_, mismatch) = rest
            .split_once(" expected ")
            .context("missing expected value")?;
        let (before, after) = mismatch
            .split_once(", got ")
            .context("missing actual value")?;
        if failures.insert(case) {
            ensure!(
                decision(before)? == mutation.expected && decision(after)? == mutation.actual,
                "unexpected first mismatch {line}"
            );
        }
    }
    let expected = mutation.cases.split(',').collect::<BTreeSet<_>>();
    ensure!(
        failures == expected,
        "expected {expected:?}, got {failures:?}\n{log}"
    );
    Ok(())
}

#[test]
#[ignore = "rebuilds the isolated decision tests for all 42 mutations"]
fn detect_all_required_mutations() -> Result<()> {
    let work = sandbox(Path::new(env!("CARGO_MANIFEST_DIR")))?;
    let dir = work.path();
    test_decisions(dir, false).context("baseline")?;
    for (index, mutation) in MUTATIONS.iter().enumerate() {
        let id = mutation.id;
        ensure!(
            id == format!("M{:02}", index + 1),
            "mutation out of sequence: {id}"
        );
        let file = dir.join(mutation.file);
        let original = fs::read_to_string(&file)?;
        ensure!(
            original.matches(mutation.before).count() == 1 && mutation.before != mutation.after,
            "{id} requires exactly one replacement in {}",
            mutation.file
        );
        let changed = original.replacen(mutation.before, mutation.after, 1);
        fs::write(&file, &changed)?;
        let result = test_decisions(dir, true).context(id)?;
        ensure!(
            fs::read_to_string(&file)? == changed,
            "{id} changed during test"
        );
        fs::write(&file, &original)?;
        verify_failure(mutation, &result).context(id)?;
        println!("{id} detected by {}", mutation.cases);
    }
    Ok(())
}
