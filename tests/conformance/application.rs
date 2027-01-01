use super::{check, example};
use anyhow::Result;
use serde_json::{Value, json};
use std::fmt::Write;
use swdf::contract::{gate, hash, receipt_digest};

const SETUP: &str = r#"
  import Application(Clients = Set(1)) as A from "./Application"
  val report = A::ReportsForCandidate.filter(e => and {
    e.binding == A::E, e.issuer == "verifier", e.cases, e.positive, e.detected,
    e.receipt > 0, e.vault == e.receipt,
  }).getOnlyElement()
  val view = A::Views.filter(v => and {
    v.operation == A::confirmed.length(), v.atStage == A::stage, v.policy == A::P,
    v.inputs == A::P.inputs, v.epoch == A::P.epoch, v.generation == A::P.generation,
    v.healthy, v.authorized, v.actor == A::Actor, v.budget, v.target == 1, v.base == A::B,
    v.head == A::candidate.head, v.tree == A::candidate.tree, v.receipt == A::evidence.receipt,
    v.protected, (A::confirmed.length() >= 2 implies v.pr == 17),
    (A::confirmed.length() == 3 implies (v.app == 42 and v.success and v.eligible)),
  }).getOnlyElement()
  action verify(e: A::Evidence): bool = all {
    A::ReportsForCandidate.contains(e), A::Verify(e)
  }
  action check(v: A::Snapshot): bool = all { A::Views.contains(v), A::Recheck(v) }
  action appliedFixture = all {
    A::remote == "PENDING", A::remote' = "APPLIED",
    A::Read, A::live' = A::live, A::stage' = A::stage, A::issued' = A::issued,
    A::sent' = A::sent, A::confirmed' = A::confirmed, A::keepWork, A::snapshot' = A::snapshot,
  }
  action confirm = all { A::Record, A::keepWork, A::snapshot' = A::snapshot }
  run frozen = A::init.then(A::Admit(A::Original))
    .then(A::Reserve).then(A::Launch(1)).then(A::Receive(A::codexAnswer(1,1)))
    .then(A::Freeze(A::Frozen)).then(A::Violation)
    .then(A::Reserve).then(A::Launch(2)).then(A::Receive(A::codexAnswer(2,2)))
    .then(A::Freeze(A::Frozen))
  run prepared = frozen.then(verify(report))
    .then(check(view)).then(check(view)).then(check(view)).then(appliedFixture).then(confirm)
    .then(check(view)).then(check(view)).then(check(view)).then(appliedFixture).then(confirm)
    .then(check(view)).then(check(view)).then(check(view)).then(appliedFixture).then(confirm)
    .then(check(view))
    .expect(A::stage == "PREPARED" and A::confirmed.length() == 3)
"#;

fn evidence(body: &mut String, snapshot: &Value) -> Result<()> {
    let plan = &snapshot["plan"];
    let c = &snapshot["candidate"];
    let binding = json!([
        plan["orderDigest"],
        plan["policyDigest"],
        c["attempt"],
        c["head"],
        c["tree"]
    ]);
    assert_eq!(hash(&binding), snapshot["proof"]["binding"]);
    let mut cases = vec![("original", String::new(), snapshot["proof"].clone())];
    for (i, (key, symbol, value)) in [
        ("order", "2", json!("0".repeat(64))),
        ("policy", r#"A::P.with("inputs",6)"#, json!("0".repeat(64))),
        ("trial", "1", json!(1)),
        ("head", "99", json!("0".repeat(40))),
        ("tree", "99", json!("0".repeat(40))),
    ]
    .into_iter()
    .enumerate()
    {
        let mut changed = binding.clone();
        changed[i] = value;
        let mut proof = snapshot["proof"].clone();
        proof["binding"] = json!(hash(&changed));
        cases.push((
            key,
            format!(r#".with("binding",A::E.with("{key}",{symbol}))"#),
            proof,
        ));
    }
    for (key, symbol, path, value) in [
        ("issuer", r#""codex""#, "/verified", json!(false)),
        ("cases", "false", "/reports/0/ran", json!([])),
        ("positive", "false", "/positiveControl", json!("FAIL")),
        (
            "detected",
            "false",
            "/mutations/0/outcome",
            json!("SURVIVED"),
        ),
    ] {
        let mut proof = snapshot["proof"].clone();
        *proof.pointer_mut(path).unwrap() = value;
        cases.push((key, format!(r#".with("{key}",{symbol})"#), proof));
    }
    for (name, change, proof) in cases {
        let mut actual = snapshot.clone();
        actual["live"]["receiptDigest"] = json!(receipt_digest(&proof));
        actual["proof"] = proof;
        let verdict = gate(&actual);
        assert_ne!(verdict, "FORMAT", "{name}");
        let phase = if verdict == "ALLOW_INTENT" {
            "HANDED_OFF"
        } else {
            "HELD"
        };
        writeln!(
            body,
            r#"run compareProof_{name}Test = frozen
            .then(verify(report{change})).expect(A::phase == "{phase}")"#
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn evidence_and_merge_gate_match_quint() -> Result<()> {
    let mut body = SETUP.to_owned();
    let snapshot = example();
    assert_eq!(gate(&snapshot), "ALLOW_INTENT");
    evidence(&mut body, &snapshot)?;
    writeln!(
        body,
        r#"run compareValidTest = prepared.then(check(view))
        .expect(A::live and A::stage == "CLAIMED" and A::issued.length() == 4)"#
    )?;
    for (name, symbol, path, value) in [
        ("inputs", "6", "/inputs/spec", json!("0".repeat(64))),
        ("epoch", "8", "/epoch", json!(8)),
        ("generation", "4", "/health/generation", json!(4)),
        (
            "policy",
            r#"A::P.with("inputs",6)"#,
            "/policyDigest",
            json!("0".repeat(64)),
        ),
        ("target", "2", "/target", json!("other")),
        ("healthy", "false", "/health/state", json!("UNKNOWN")),
        ("authorized", "false", "/authorized", json!(false)),
        ("budget", "false", "/withinBudget", json!(false)),
        ("base", "11", "/base", json!("0".repeat(40))),
        ("head", "99", "/head", json!("0".repeat(40))),
        ("tree", "99", "/tree", json!("0".repeat(40))),
        ("receipt", "0", "/receiptDigest", json!("0".repeat(64))),
        ("protected", "false", "/protected", json!(false)),
        ("pr", "18", "/pr", json!(18)),
        ("app", "43", "/app", json!(43)),
        ("success", "false", "/status", json!("failure")),
        ("eligible", "false", "/eligible", json!(false)),
    ] {
        let mut changed = snapshot.clone();
        *changed["live"].pointer_mut(path).unwrap() = value;
        let verdict = gate(&changed);
        assert_ne!(verdict, "FORMAT", "{name}");
        let allowed = verdict == "ALLOW_INTENT";
        writeln!(
            body,
            r#"run compareMerge_{name}Test = prepared
          .then(check(view.with("{name}",{symbol})))
          .expect(and {{ A::live == {allowed}, (A::stage == "CLAIMED") == {allowed},
                          (A::issued.length() == 4) == {allowed} }})"#
        )?;
    }
    check(
        &[
            "domain/application/Dispatch.qnt",
            "domain/application/Release.qnt",
            "domain/application/Application.qnt",
        ],
        &body,
        28,
    )?;
    Ok(())
}
