use super::*;
use crate::{candidate_git::git, verifier::Review};
use std::fs;

const WRITES: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];

fn correct() -> Result<Simulation> {
    let mut sim = Simulation::load(false)?;
    sim.answers.remove(0);
    Ok(sim)
}

fn remote(sim: &Simulation) -> Result<Local> {
    Local::new(&sim.dir.path().join("repo"), &sim.config, sim.vault())
}

fn requests(sim: &Simulation) -> Result<Value> {
    Ok(json!(
        remote(sim)?.requests(sim.order["workId"].as_str().unwrap())?
    ))
}

fn build(sim: &Simulation, f: &Factory) -> Result<Value> {
    let admitted = f.admit(&sim.order.to_string())?;
    let job = f.build(&admitted["job"], &json!([]), &json!({}))?;
    assert_eq!(job["phase"], "VERIFY", "{}", job["reason"]);
    Ok(job)
}

fn before_write(sim: &Simulation, f: &Factory, kind: &str) -> Result<Value> {
    let mut job = f.verify(&build(sim, f)?)?;
    assert_eq!(job["phase"], "PUBLISHING", "{}", job["reason"]);
    for op in WRITES {
        if op == kind {
            return Ok(job);
        }
        job = f.observe(&f.publish(&job)?, false)?;
        assert!(
            job["done"].as_array().unwrap().contains(&json!(op)),
            "{op}: {}",
            job["reason"]
        );
    }
    anyhow::bail!("OPERATION")
}

struct Checkpoint {
    sim: Rc<Simulation>,
    start: u64,
    job: Value,
    kind: &'static str,
}

impl Checkpoint {
    fn new(input: Simulation, kind: &'static str) -> Result<Self> {
        let sim = Rc::new(input);
        let f = sim.start()?;
        let job = before_write(&sim, &f, kind)?;
        drop(f);
        fs::copy(sim.vault(), sim.dir.path().join("checkpoint.sqlite"))?;
        let start = sim.now();
        Ok(Self {
            sim,
            start,
            job,
            kind,
        })
    }

    fn restore(&self) -> Result<Factory> {
        self.sim.now.set(self.start);
        fs::copy(
            self.sim.dir.path().join("checkpoint.sqlite"),
            self.sim.vault(),
        )?;
        self.sim.connect()
    }

    fn stopped(&self, f: &Factory, reason: Option<&str>) -> Result<()> {
        let id = key_of(&self.sim.order);
        let current = f.ledger.load(&id)?;
        assert_eq!(current["phase"], "HELD", "{}", current["reason"]);
        if let Some(reason) = reason {
            assert_eq!(current["reason"], reason);
        }
        assert!(!f.ledger.get("revoked", &id)?.is_null());
        assert!(
            f.ledger
                .get("operation", &format!("{id}/{}", self.kind))?
                .is_null()
        );
        assert_eq!(requests(&self.sim)?, self.job["done"]);
        assert_eq!(
            json!(remote(&self.sim)?.ref_sha("main")?),
            self.sim.order["base"]
        );
        Ok(())
    }
}

fn material(group: &str) -> Result<(Simulation, std::path::PathBuf)> {
    let mut sim = correct()?;
    let file = sim.dir.path().join("input");
    fs::write(&file, "approved")?;
    sim.config["files"][group] = json!({"example":file});
    Ok((sim, file))
}

#[test]
fn a20_replacement_and_restoration_invalidate_all_five_protected_inputs() -> Result<()> {
    for group in ["spec", "tests", "verifier", "dependencies", "environment"] {
        let (sim, file) = material(group)?;
        let cp = Checkpoint::new(sim, "createRef")?;
        let f = cp.restore()?;
        let handle = f.prepare(&cp.job)?.unwrap();
        fs::write(&file, "different")?;
        f.consume(handle)?;
        cp.stopped(&f, Some("STALE"))?;
        drop(f);
        fs::write(&file, "approved")?;
        let f = cp.restore()?;
        assert!(f.prepare(&cp.job)?.is_none());
        cp.stopped(&f, Some("STALE"))?;
    }
    Ok(())
}

fn recertify(sim: &Simulation, auth: &Authority<'_>) -> Result<()> {
    let mut q = auth.approval(&sim.order)?["plan"]["qualification"].clone();
    auth.stop("DEGRADED", "VERIFIER", &Value::Null)?;
    q["generation"] = auth.begin()?;
    let mut grant = auth.certificate(&q)?;
    grant["report"] = json!({"evidence":digest(&q)});
    let beat = json!({"type":"monitor","scope":auth.scope(),"generation":q["generation"],
        "configDigest":q["configDigest"],"at":sim.now(),"evidence":digest(&q)});
    auth.grant(&seal(&sim.maintainer, &grant), &seal(&sim.monitor, &beat))
}

#[test]
fn a20_a21_a23_a32_recheck_liveness_and_revocations_before_each_of_four_writes() -> Result<()> {
    for kind in WRITES {
        let cp = Checkpoint::new(correct()?, kind)?;
        let sim = &cp.sim;
        let id = key_of(&sim.order);
        for scenario in [
            "expired",
            "clock",
            "rollback",
            "revoke",
            "stop",
            "requalify",
            "dependency",
        ] {
            let f = cp.restore()?;
            let handle = f.prepare(&cp.job)?.unwrap();
            let auth = f.auth();
            match scenario {
                "expired" => sim.now.set(cp.start + 120),
                "clock" => sim.now.set(0),
                "rollback" => sim.now.set(cp.start - 1),
                "revoke" => auth.revoke(&sim.order, "EVIDENCE")?,
                "stop" => auth.stop("SUSPENDED", "MANUAL", &Value::Null)?,
                "requalify" => recertify(sim, &auth)?,
                "dependency" => {
                    let changed = auth.gov().change("listing", "revision")?;
                    assert_eq!(changed.as_array().unwrap().len(), 1);
                    assert_eq!(auth.gov().change("listing", "restored")?, json!([]));
                }
                _ => unreachable!(),
            }
            f.consume(handle)?;
            cp.stopped(&f, None)?;
        }
        let f = cp.restore()?;
        let handle = f.prepare(&cp.job)?.unwrap();
        assert_eq!(
            f.auth().gov().change("unrelated", "no dependency")?,
            json!([])
        );
        sim.now.set(cp.start + 119);
        let issued = f.consume(handle)?;
        assert_eq!(issued["pending"], kind);
        f.auth().stop("SUSPENDED", "AFTER_DISPATCH", &Value::Null)?;
        // The remote is applying a request that had already left the sender.
        let op = f.ledger.get("operation", &format!("{id}/{kind}"))?;
        f.github.send(&op["request"], &|_| true)?;
        f.drive(&issued)?;
        let applied = f.ledger.load(&id)?;
        assert_eq!(
            applied["phase"],
            if kind == "merge" { "MERGED" } else { "HELD" }
        );
        let mut expected = cp.job["done"].clone();
        expected.as_array_mut().unwrap().push(json!(kind));
        assert_eq!(requests(sim)?, expected);
        let target = if kind == "merge" {
            &applied["merge"]
        } else {
            &sim.order["base"]
        };
        assert_eq!(&json!(remote(sim)?.ref_sha("main")?), target);
        let trace = f.ledger.trace(&id)?;
        let row = trace
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["event"] == "OBSERVE" && r["evidence"]["kind"] == kind)
            .unwrap();
        assert_eq!(row["evidence"]["revoked"]["reason"], "AFTER_DISPATCH");
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Fault {
    Clock,
    Input,
    Receipt,
    Repeat,
    MissingBaseline,
    MissingBusiness,
    BadRed,
    BadFailure,
}

struct FaultReview {
    real: Box<dyn Review>,
    sim: Rc<Simulation>,
    fault: Fault,
}

fn inject(sim: &Rc<Simulation>, mut f: Factory, fault: Fault) -> Factory {
    f.review = Box::new(FaultReview {
        real: f.review,
        sim: sim.clone(),
        fault,
    });
    f
}

impl Review for FaultReview {
    fn verify(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        assert!(
            !matches!(self.fault, Fault::Repeat),
            "unexpected second verifier run"
        );
        let mut result = self.real.verify(order, plan, candidate)?;
        if !matches!(
            self.fault,
            Fault::MissingBaseline | Fault::MissingBusiness | Fault::BadRed | Fault::BadFailure
        ) {
            return Ok(result);
        }
        let reports = result["proof"]["reports"].as_array().unwrap();
        let index = reports
            .iter()
            .position(|r| {
                if matches!(self.fault, Fault::BadFailure) {
                    r["result"] == "FAIL"
                } else {
                    r["id"] == "control"
                }
            })
            .unwrap();
        let hash = reports[index]["artifact"].as_str().unwrap().to_owned();
        let mut artifact = result["artifacts"]
            .as_object_mut()
            .unwrap()
            .remove(&hash)
            .unwrap();
        match self.fault {
            Fault::MissingBaseline => {
                artifact["before"]["regression"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            Fault::MissingBusiness => {
                artifact["before"]["business"].as_array_mut().unwrap().pop();
            }
            Fault::BadRed => {
                artifact["before"]["red"]["expected"] = artifact["before"]["red"]["actual"].clone()
            }
            Fault::BadFailure => {
                let row = artifact["cases"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| r["result"] == "FAIL")
                    .unwrap();
                row["actual"] = row["expected"].clone();
            }
            _ => unreachable!(),
        }
        let hash = digest(&artifact);
        result["proof"]["reports"][index]["artifact"] = json!(hash);
        result["artifacts"][hash] = artifact;
        result["receipt"] = seal(
            &self.sim.verifier,
            &receipt_for(plan, candidate, &result["proof"])?,
        );
        Ok(result)
    }

    fn read_receipt(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        let mut receipt = self.real.read_receipt(order, plan, candidate)?;
        match self.fault {
            Fault::Clock => self.sim.now.set(self.sim.now() + 120),
            Fault::Input => {
                let file = self.sim.dir.path().join("input");
                fs::write(&file, "replacement")?;
                fs::write(&file, "approved")?;
            }
            Fault::Receipt => receipt["signature"] = "invalid".into(),
            _ => {}
        }
        Ok(receipt)
    }
}

#[test]
fn a23_recheck_clock_after_git_and_receipt_reads_at_consumption() -> Result<()> {
    let cp = Checkpoint::new(correct()?, "createRef")?;
    let f = cp.restore()?;
    let handle = f.prepare(&cp.job)?.unwrap();
    let f = inject(&cp.sim, f, Fault::Clock);
    f.consume(handle)?;
    cp.stopped(&f, Some("QUALIFICATION"))?;
    assert_eq!(f.auth().current()?["state"], "UNKNOWN");
    cp.sim.now.set(cp.start);
    assert!(f.auth().health()?.is_null());
    Ok(())
}

#[test]
fn a09_resume_saved_verification_without_a_second_execution() -> Result<()> {
    let sim = Rc::new(correct()?);
    let f = sim.start()?;
    let job = build(&sim, &f)?;
    let plan = f.auth().approval(&sim.order)?["plan"].clone();
    let verified = f.review.verify(&sim.order, &plan, &job["candidate"])?;
    let reference = store_evidence(&f.ledger, &verified)?;
    drop(f);
    let other = inject(&sim, sim.connect()?, Fault::Repeat);
    let reply = other.resume(
        &key_of(&sim.order),
        job["version"].as_u64().unwrap(),
        job["owner"].as_u64().unwrap(),
        |_| true,
    )?;
    assert_eq!(reply["phase"], "MERGED");
    assert_eq!(
        other.ledger.audit(reply["auditRef"].as_str().unwrap())?["proofRef"],
        reference
    );
    Ok(())
}

#[test]
fn a07_a14_uncommitted_sending_transaction_is_rejected() -> Result<()> {
    let sim = Rc::new(correct()?);
    let f = sim.start()?;
    let job = before_write(&sim, &f, "createRef")?;
    f.ledger.db.execute_batch("BEGIN IMMEDIATE;")?;
    assert_eq!(f.publish(&job).unwrap_err().to_string(), "OPEN_TRANSACTION");
    f.ledger.db.execute_batch("ROLLBACK;")?;
    assert_eq!(requests(&sim)?, json!([]));
    Ok(())
}

#[test]
fn a04_a17_verifier_uses_the_frozen_commit_and_reuses_only_its_signed_observation() -> Result<()> {
    let sim = Rc::new(correct()?);
    let f = sim.start()?;
    let job = build(&sim, &f)?;
    let candidate = &job["candidate"];
    let plan = f.auth().approval(&sim.order)?["plan"].clone();
    fs::write(
        sim.dir.path().join("repo/src/pager.ts"),
        "not the frozen source",
    )?;
    let observed = f.review.verify(&sim.order, &plan, candidate)?;
    let other = sim.connect()?;
    assert_eq!(
        other.review.read_receipt(&sim.order, &plan, candidate)?,
        observed["receipt"]
    );
    assert_eq!(other.review.verify(&sim.order, &plan, candidate)?, observed);
    let mut changed = candidate.clone();
    changed["tree"] = "a".repeat(40).into();
    assert_eq!(
        other
            .review
            .read_receipt(&sim.order, &plan, &changed)
            .unwrap_err()
            .to_string(),
        "STALE"
    );
    let result = f.drive(&job)?;
    assert_eq!(result["phase"], "MERGED");
    let applied = f.ledger.load(&key_of(&sim.order))?;
    assert_eq!(
        f.ledger
            .get("proof", applied["proofRef"].as_str().unwrap())?["receipt"],
        observed["receipt"]
    );
    Ok(())
}

#[test]
fn a20_a21_missing_receipt_prevents_issue_and_restoration_cannot_revive_it() -> Result<()> {
    let cp = Checkpoint::new(correct()?, "createRef")?;
    let f = cp.restore()?;
    let handle = f.prepare(&cp.job)?.unwrap();
    let duplicate = f.prepare(&cp.job)?.unwrap();
    let file = cp.sim.dir.path().join("review.sqlite");
    let backup = file.with_extension("backup");
    fs::rename(&file, &backup)?;
    f.consume(handle)?;
    cp.stopped(&f, Some("MISSING_RECEIPT"))?;
    assert!(!file.exists());
    fs::rename(&backup, &file)?;
    assert!(f.consume(duplicate)?.is_null());
    drop(f);
    let reopened = cp.sim.connect()?;
    assert_eq!(reopened.submit(&cp.sim.order.to_string())?["phase"], "HELD");
    cp.stopped(&reopened, Some("MISSING_RECEIPT"))?;
    Ok(())
}

fn tampered(sim: Simulation, fault: Fault, expected: &str) -> Result<()> {
    let sim = Rc::new(sim);
    let f = inject(&sim, sim.start()?, fault);
    let result = f.submit(&sim.order.to_string())?;
    let row = f.ledger.audit(result["auditRef"].as_str().unwrap())?;
    assert_eq!(row["phase"], "HELD");
    assert_eq!(row["reason"], expected);
    assert_eq!(row["attempt"], 1);
    assert_eq!(requests(&sim)?, json!([]));
    Ok(())
}

#[test]
fn a05_a06_receipt_disagreement_blocks_repairs_and_publication() -> Result<()> {
    tampered(Simulation::load(false)?, Fault::Receipt, "RECEIPT")?;
    tampered(correct()?, Fault::Receipt, "RECEIPT")
}

#[test]
fn a06_a18_signed_controls_still_require_baseline_business_and_red_checks() -> Result<()> {
    for fault in [
        Fault::MissingBaseline,
        Fault::MissingBusiness,
        Fault::BadRed,
    ] {
        tampered(correct()?, fault, "CONTROL")?;
    }
    Ok(())
}

#[test]
fn a05_a19_signed_contradictory_measurement_cannot_authorize_a_repair() -> Result<()> {
    tampered(Simulation::load(false)?, Fault::BadFailure, "INCONSISTENT")
}

#[test]
fn a25_incorrect_private_expectation_stops_before_the_first_reservation() -> Result<()> {
    let mut sim = correct()?;
    let profile = &sim.config["profile"];
    let case = &profile["cases"]["private-AC-2"]["middle"];
    assert_eq!(case["args"], json!([4, 10]));
    let call = json!({"method":case["method"],"args":case["args"]});
    let observed = crate::runner::execute(&json!({
        "source": profile["reference"], "calls": [call], "limits": profile["limits"]
    }))?;
    assert_eq!(observed, json!([true]));
    sim.config["profile"]["cases"]["private-AC-2"]["middle"]["expected"] = false.into();
    let sim = Rc::new(sim);
    let f = sim.start()?;
    let result = f.submit(&sim.order.to_string())?;
    let row = f.ledger.audit(result["auditRef"].as_str().unwrap())?;
    assert_eq!(row["phase"], "HELD");
    assert_eq!(row["reason"], "BASIS");
    assert_eq!(row["attempt"], 0);
    assert_eq!(row["cost"], 0);
    let trace = f.ledger.trace(&key_of(&sim.order))?;
    assert!(
        !trace
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["event"] == "RESERVE")
    );
    assert_eq!(requests(&sim)?, json!([]));
    Ok(())
}

#[test]
fn a01_a04_a16_two_file_repair_merges_one_exact_tree_after_all_three_criteria_pass() -> Result<()> {
    let sim = Rc::new(Simulation::load(true)?);
    let f = sim.start()?;
    let result = f.submit(&sim.order.to_string())?;
    let row = f.ledger.audit(result["auditRef"].as_str().unwrap())?;
    assert_eq!(row["phase"], "MERGED", "{}", row["reason"]);
    assert_eq!(row["attempt"], 2);
    let names = |v: &Value| {
        let mut a = v.as_array().unwrap().clone();
        a.sort_by_key(Value::to_string);
        a
    };
    assert_eq!(
        names(&row["candidate"]["modified"]),
        names(&sim.order["files"])
    );
    let sha = row["merge"].as_str().unwrap();
    let merge = remote(&sim)?.commit(sha)?;
    assert_eq!(
        merge["parents"],
        json!([sim.order["base"], row["candidate"]["head"]])
    );
    assert_eq!(merge["tree"], row["candidate"]["tree"]);
    for (path, expr) in [
        ("src/pager.ts", "return p < n;"),
        ("src/remaining.ts", "return n - p;"),
    ] {
        let content = git(
            &sim.dir.path().join("repo"),
            &["show", &format!("{sha}:{path}")],
            None,
        )?;
        assert!(content.contains(expr), "{path}");
    }
    let proof = f.ledger.get("proof", row["proofRef"].as_str().unwrap())?["proof"].clone();
    let reports = proof["reports"].as_array().unwrap();
    assert_eq!(reports.len(), 10);
    let total: usize = reports
        .iter()
        .filter(|r| r["id"] != "static" && r["id"] != "control")
        .map(|r| r["ran"].as_array().unwrap().len())
        .sum();
    assert_eq!(total, 221);
    let outcomes: Vec<_> = proof["mutations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["outcome"])
        .collect();
    assert_eq!(json!(outcomes), json!(["KILLED", "KILLED", "KILLED"]));
    assert_eq!(requests(&sim)?, json!(WRITES));
    Ok(())
}

#[test]
fn a20_replacing_an_input_while_reading_the_receipt_blocks_the_write() -> Result<()> {
    let (sim, _) = material("tests")?;
    let cp = Checkpoint::new(sim, "createRef")?;
    let f = cp.restore()?;
    let handle = f.prepare(&cp.job)?.unwrap();
    let f = inject(&cp.sim, f, Fault::Input);
    f.consume(handle)?;
    cp.stopped(&f, Some("STALE"))
}

#[cfg(unix)]
#[test]
fn a20_running_verifier_cannot_attest_a_replacement_binary() -> Result<()> {
    use std::{env, process::Command};
    let exe = env::current_exe()?;
    let flag = "SWDF_TEST_REPLACEMENT_BINARY";
    if let Some(copy) = env::var_os(flag) {
        assert_eq!(Path::new(&copy), exe);
        let data: Value = serde_json::from_str(include_str!("../../examples/pager/single.json"))?;
        measure(&data["config"], &Value::Null)?;
        fs::rename(exe.with_extension("updated"), &exe)?;
        assert!(measure(&data["config"], &Value::Null).is_err());
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let copy = dir.path().canonicalize()?.join("review");
    // With fs::copy a concurrent fork can inherit the writer and cause ETXTBSY on Linux.
    assert!(Command::new("cp").arg(&exe).arg(&copy).status()?.success());
    fs::write(copy.with_extension("updated"), "deployment changed")?;
    let test = "demo::validity::a20_running_verifier_cannot_attest_a_replacement_binary";
    let child = Command::new(&copy)
        .args(["--exact", test])
        .env(flag, &copy)
        .output()?;
    assert!(
        child.status.success(),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    assert_eq!(fs::read_to_string(copy)?, "deployment changed");
    Ok(())
}

struct OneShotClock {
    sim: Rc<Simulation>,
    fault: Cell<Option<(usize, u64)>>,
}

impl Services for OneShotClock {
    fn now(&self) -> u64 {
        match self.fault.take() {
            Some((0, value)) => return value,
            Some((remaining, value)) => self.fault.set(Some((remaining - 1, value))),
            None => {}
        }
        self.sim.now()
    }
    fn authorize(&self, p: &str, id: &str) -> Result<bool> {
        self.sim.authorize(p, id)
    }
    fn reserve(&self, p: &Value) -> Result<bool> {
        self.sim.reserve(p)
    }
    fn continuity(&self, a: &str, k: &str) -> Result<bool> {
        self.sim.continuity(a, k)
    }
}

fn clock_trial(prior_reads: usize, fault: impl FnOnce(u64) -> u64) -> Result<()> {
    let s = Rc::new(correct()?);
    let factory = s.start()?;
    let start = s.now();
    let mut first = s.order.clone();
    first["workId"] = json!("CLOCK-1");
    let auth = factory.auth();
    seed_proposal(&auth.gov(), &first, start)?;
    auth.approve(&seal(
        &s.maintainer,
        &auth.draft(&first, start + 3600, &Value::Null)?,
    ))?;
    let clock = Rc::new(OneShotClock {
        sim: s.clone(),
        fault: Cell::new(None),
    });
    let f = Factory::connect(
        factory.config,
        factory.keys,
        factory.candidate,
        factory.github,
        factory.review,
        clock.clone(),
    )?;
    let job = f.admit(&first.to_string())?["job"].clone();
    assert_eq!(job["phase"], "ADMITTED");

    clock.fault.set(Some((prior_reads, fault(start))));
    let result = f.build(&job, &json!([]), &json!({}))?;
    assert_eq!(result["phase"], "HELD");
    assert_eq!(result["reason"], "QUALIFICATION");
    assert_eq!(s.now(), start);
    drop(f);
    drop(factory.ledger);

    let reopened = s.connect()?;
    let auth = reopened.auth();
    let h = auth.current()?;
    assert_eq!(h["generation"], job["generation"]);
    assert_eq!(h["state"], "UNKNOWN");
    let faults = reopened.ledger.history("fault", &auth.scope())?;
    assert_eq!(faults.as_array().unwrap().len(), 1);
    assert_eq!(faults[0]["reason"], "R15_R16");
    for order in [&first, &s.order] {
        assert!(!reopened.ledger.get("revoked", &key_of(order))?.is_null());
    }
    let next = reopened.client().submit("demo", &s.order.to_string())?;
    assert_eq!(next["phase"], "HELD");
    assert_eq!(requests(&s)?, json!([]));
    Ok(())
}

#[test]
fn a23_one_missing_clock_read_revokes_the_generation() -> Result<()> {
    for prior_reads in 0..=2 {
        clock_trial(prior_reads, |_| 0)?;
    }
    Ok(())
}

#[test]
fn a23_one_backwards_clock_read_revokes_the_generation() -> Result<()> {
    clock_trial(0, |now| now - 1)
}

#[test]
fn a23_one_monitor_deadline_crossing_revokes_the_generation() -> Result<()> {
    clock_trial(0, |now| now + 120)
}

#[test]
fn a23_a24_schedule_and_monitor_expire_independently_and_simultaneously() -> Result<()> {
    for scenario in [
        "valid",
        "missed",
        "manual",
        "old",
        "expired",
        "silent",
        "both",
        "late",
        "repeat",
        "delayed-failure",
    ] {
        let sim = Rc::new(correct()?);
        let f = sim.connect()?;
        let auth = f.auth();
        let start = sim.now();
        let generation = auth.begin()?;
        let mut grant =
            auth.certificate(&json!({"generation":generation,"changeClass":"navigation",
            "issuedAt":start,"expiresAt":start+3600,"maxGap":600,
            "schedule":[{"id":"scheduled","start":start+300,"deadline":start+600}]}))?;
        let q = grant["qualification"].clone();
        grant["report"] = json!({"evidence":digest(&q)});
        let heartbeat = |extra: Value| {
            let mut data = json!({"type":"monitor","scope":auth.scope(),"generation":generation,
                "configDigest":q["configDigest"],"at":sim.now(),"evidence":digest(&json!(sim.now()))});
            data.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            seal(&sim.monitor, &data)
        };
        auth.grant(&seal(&sim.maintainer, &grant), &heartbeat(json!({})))?;
        seed_proposal(&auth.gov(), &sim.order, start)?;
        auth.approve(&seal(
            &sim.maintainer,
            &auth.draft(&sim.order, start + 3600, &Value::Null)?,
        ))?;
        let mut run = json!({"id":"scheduled","generation":generation,"configDigest":q["configDigest"],
            "trigger":"SCHEDULED","verdict":"PASS"});
        let beat = |extra| auth.report(&heartbeat(extra));
        match scenario {
            "delayed-failure" => {
                sim.now.set(start + 301);
                let mut failed = run.clone();
                failed["verdict"] = "FAIL".into();
                let failure = heartbeat(json!({"run":failed}));
                let stale_pass = heartbeat(json!({"run":run}));
                sim.now.set(start + 302);
                let latest = heartbeat(json!({}));
                assert_eq!(auth.report(&latest)?, true);
                sim.now.set(start + 303);
                assert_eq!(
                    auth.report(&stale_pass).unwrap_err().to_string(),
                    "OUT_OF_ORDER"
                );
                assert!(!auth.health()?.is_null());
                assert_eq!(auth.report(&failure)?, false);
                assert_eq!(auth.report(&failure)?, false);
                sim.now.set(start + 305);
                assert_eq!(beat(json!({"run":run}))?, false);
                let current = auth.current()?;
                assert_eq!(current["monitorAt"], start + 302);
                assert_eq!(current["monitor"], digest(&latest));
                assert_eq!(
                    current["completed"],
                    json!([{"ref":digest(&failure),"at":start+303}])
                );
                assert_eq!(f.ledger.get("monitor", &digest(&failure))?, failure);
                sim.now.set(start + 601);
            }
            "expired" => {
                for delta in [500, 1000, 1500, 2000, 2500, 3000, 3500, 3599] {
                    sim.now.set(start + delta);
                    assert_eq!(
                        beat(if delta == 500 {
                            json!({"run":run})
                        } else {
                            json!({})
                        })?,
                        true
                    );
                }
                sim.now.set(start + 3600);
            }
            "missed" | "late" | "silent" | "both" => {
                sim.now.set(start + 599);
                if scenario == "silent" {
                    assert_eq!(beat(json!({"run":run}))?, true);
                } else if scenario != "both" {
                    assert_eq!(beat(json!({}))?, true);
                }
                assert!(!auth.health()?.is_null());
                sim.now
                    .set(sim.now() + if scenario == "silent" { 600 } else { 1 });
                if scenario == "late" {
                    assert_eq!(beat(json!({"run":run}))?, false);
                }
            }
            _ => {
                sim.now.set(start + 300);
                if scenario == "manual" {
                    run["trigger"] = "MANUAL".into();
                }
                if scenario == "old" {
                    run["generation"] = 2.into();
                }
                assert_eq!(
                    beat(json!({"run":run}))?,
                    json!(matches!(scenario, "valid" | "repeat"))
                );
                if scenario == "repeat" {
                    assert_eq!(beat(json!({"run":run}))?, true);
                    sim.now.set(start + 301);
                    assert_eq!(beat(json!({"run":run}))?, false);
                }
            }
        }
        assert_eq!(!auth.health()?.is_null(), scenario == "valid", "{scenario}");
        if scenario == "valid" {
            continue;
        }
        assert_eq!(auth.current()?["state"], "UNKNOWN");
        sim.now.set(start + 1);
        assert_eq!(beat(json!({}))?, false);
        assert!(!f.ledger.get("revoked", &key_of(&sim.order))?.is_null());
        assert_eq!(beat(json!({"fault":"SUSPENDED"}))?, false);
        assert_eq!(auth.current()?["state"], "SUSPENDED");
    }
    Ok(())
}

#[test]
fn a28_standalone_shadow_review_reports_a_miss_without_issuing_any_send_right() -> Result<()> {
    use crate::authority::shadow_review;
    let good: Value = serde_json::from_str(include_str!("../../spec/example.json"))?;
    let mut defect = good.clone();
    defect["candidate"]["parents"] = json!(["f".repeat(40)]);
    let mut guard = good.clone();
    guard["live"]["authorized"] = false.into();
    let mut plan = vec![];
    let mut samples = vec![];
    for (id, expected, snapshot) in [
        ("normal", "ALLOW_INTENT", &good),
        ("defect", "PARENT", &defect),
        ("constraint", "GUARD", &guard),
    ] {
        plan.push(json!({"group":id,"id":id,"criteria":["AC-1","AC-2"],"expected":expected}));
        samples.push(json!({"id":id,"human":expected,"snapshot":snapshot,"evidence":format!("archive-{id}")}));
    }
    let mut shadow = json!({"criteria":good["order"]["criteria"],"plan":plan,"samples":samples});
    assert_eq!(shadow_review(&shadow)?["decision"], "REVIEW");
    shadow["samples"][1]["snapshot"] = good;
    let result = shadow_review(&shadow)?;
    assert_eq!(result["misses"], 1);
    assert_eq!(result["decision"], "HELD");
    Ok(())
}
