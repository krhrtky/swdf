use super::*;
use crate::{call, verifier::Review};
use anyhow::bail;

const WRITES: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];

pub(super) fn setup() -> Result<(Rc<Simulation>, Factory)> {
    let mut s = Simulation::load(false)?;
    s.answers.remove(0);
    let s = Rc::new(s);
    let f = s.start()?;
    Ok((s, f))
}
pub(super) fn before(s: &Simulation, f: &Factory, kind: &str) -> Result<Value> {
    let admitted = f.admit(&s.order.to_string())?["job"].clone();
    let frozen = f.build(&admitted, &json!([]), &json!({}))?;
    let mut job = f.verify(&frozen)?;
    assert_eq!(job["phase"], "PUBLISHING", "{}", job["reason"]);
    for op in WRITES {
        if op == kind {
            return Ok(job);
        }
        let pending = f.publish(&job)?;
        assert_eq!(pending["pending"], op);
        job = f.observe(&pending, false)?;
    }
    bail!("UNKNOWN_OPERATION")
}
fn remote(s: &Simulation) -> Result<Local> {
    Local::new(&s.dir.path().join("repo"), &s.config, s.vault())
}
pub(super) fn requests(s: &Simulation) -> Result<Vec<String>> {
    remote(s)?.requests(s.order["workId"].as_str().unwrap())
}
pub(super) fn write_trace(name: &str, rows: &Value) -> Result<()> {
    if let Some(dir) = std::env::var_os("SWDF_TRACE_DIR") {
        std::fs::write(
            Path::new(&dir).join(format!("{name}.json")),
            serde_json::to_vec(rows)?,
        )?;
    }
    Ok(())
}
pub(super) fn send(s: &Simulation, f: &Factory, kind: &str) -> Result<()> {
    let op = f
        .ledger
        .get("operation", &format!("{}/{kind}", key_of(&s.order)))?;
    let response = f.github.send(&op["request"], &|_| true)?;
    assert!(matches!(response["code"].as_u64(), Some(200 | 201)));
    Ok(())
}

#[test]
fn r04_type_error_in_a_repair_stops_before_any_publication() -> Result<()> {
    let mut s = Simulation::load(false)?;
    let content = &mut s.answers[1]["changes"][0]["content"];
    *content = content
        .as_str()
        .unwrap()
        .replace("return p < n;", "return p < n || (1 === 2);")
        .into();
    let s = Rc::new(s);
    let f = s.start()?;
    let reply = f.client().submit("demo", &s.order.to_string())?;
    let job = f.ledger.load(&key_of(&s.order))?;
    assert_eq!(reply["phase"], "HELD");
    assert_eq!(job["attempt"], 2);
    assert_eq!(job["reason"], "SCOPE");
    assert!(requests(&s)?.is_empty());
    Ok(())
}

#[test]
fn a01_a04_a16_repair_evidence_and_duplicate_requests() -> Result<()> {
    for multi in [false, true] {
        let s = Rc::new(Simulation::load(multi)?);
        let f = s.start()?;
        let key = key_of(&s.order);
        let raw = s.order.to_string();
        let client = f.client();
        assert!(client.submit("stranger", &raw).is_err());
        let done = client.submit("demo", &raw)?;
        assert_eq!(done["phase"], "MERGED");
        let other = s.connect()?;
        assert_eq!(other.submit(&raw)?, done);
        let mut conflict = s.order.clone();
        conflict["goal"] = json!("different");
        assert_eq!(other.submit(&conflict.to_string())?, "KEY_CONFLICT");
        let audit = done["auditRef"].as_str().unwrap();
        assert!(client.audit("stranger", &key, audit).is_err());
        let job = client.audit("demo", &key, audit)?;
        assert_eq!(job["attempt"], 2);
        assert_eq!(job["cost"], 20);
        assert_eq!(requests(&s)?, WRITES);
        let merged = remote(&s)?.commit(job["merge"].as_str().unwrap())?;
        assert_eq!(
            merged["parents"],
            json!([s.order["base"], job["candidate"]["head"]])
        );
        assert_eq!(merged["tree"], job["candidate"]["tree"]);
        assert_eq!(remote(&s)?.ref_sha("main")?.unwrap(), job["merge"]);
        let saved = f.ledger.get("proof", job["proofRef"].as_str().unwrap())?;
        let receipt = saved["receipt"]["data"]["receiptDigest"].as_str().unwrap();
        let report = client.evidence("demo", &key, receipt, "private-AC-1")?;
        assert_eq!(report["report"]["result"], "PASS");
        let artifact = report["report"]["artifact"].as_str().unwrap();
        assert!(
            remote(&s)?.pull(job["pr"].as_u64().unwrap())?["body"]
                .as_str()
                .unwrap()
                .contains(artifact)
        );
        assert_eq!(
            client.evidence("demo", &key, artifact, "private-AC-1")?,
            report
        );
        assert!(
            client
                .evidence("demo", &key, "other", "private-AC-1")
                .is_err()
        );
        let trace = f.ledger.trace(&key)?;
        let rows = trace.as_array().unwrap();
        let failed = rows
            .iter()
            .find(|r| r["evidence"]["failedProof"].is_string())
            .unwrap();
        let proof = f
            .ledger
            .get("proof", failed["evidence"]["failedProof"].as_str().unwrap())?;
        for (suite, expected) in [("public-AC-1", "PASS"), ("private-AC-1", "FAIL")] {
            let actual = proof["proof"]["reports"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == suite)
                .unwrap();
            assert_eq!(actual["result"], expected);
        }
        assert_eq!(
            saved["proof"]["mutations"].as_array().unwrap().len(),
            if multi { 3 } else { 2 }
        );
        if !multi {
            write_trace("repair", &trace)?
        }
    }
    Ok(())
}

#[test]
fn a02_refuse_invalid_unapproved_or_contradictory_requests_before_spending() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.connect()?;
    let mut order = s.order.clone();
    order["live"] = json!({});
    assert_eq!(f.submit(&order.to_string())?, "INVALID_ORDER");
    assert_eq!(
        f.submit(&s.order.to_string().replace("\"v\":1", "\"v\":2,\"v\":1"))?,
        "INVALID_ORDER"
    );
    let mut clash = s.order.clone();
    clash["workId"] = json!("clash");
    clash["criteria"][1]["given"] = clash["criteria"][0]["given"].clone();
    for (request, why) in [(&s.order, "UNAPPROVED"), (&clash, "CONTRADICTION")] {
        assert_eq!(f.submit(&request.to_string())?["phase"], "HELD");
        let job = f.ledger.load(&key_of(request))?;
        assert_eq!(job["cost"], 0);
        assert_eq!(job["reason"], why);
    }
    assert!(requests(&s)?.is_empty());
    Ok(())
}

#[test]
fn a05_repeated_failures_attempt_and_cost_limits() -> Result<()> {
    for (expressions, budget, attempt, why) in [
        (vec!["false", "false"], 30, 2, "REPEATED"),
        (vec!["false", "p > n", "p === n", "p < n"], 50, 3, "BUDGET"),
        (vec!["false"], 19, 1, "BUDGET"),
        (vec!["p < n"], 9, 0, "BUDGET"),
    ] {
        let mut s = Simulation::load(false)?;
        s.config["runtime"]["budget"] = json!(budget);
        s.answers = expressions
            .into_iter()
            .map(|expr| {
                let mut a = s.answers[1].clone();
                a["changes"][0]["content"] = json!(
                    a["changes"][0]["content"]
                        .as_str()
                        .unwrap()
                        .replace("return p < n;", &format!("return {expr};"))
                );
                a
            })
            .collect();
        let s = Rc::new(s);
        let f = s.start()?;
        assert_eq!(f.submit(&s.order.to_string())?["phase"], "HELD");
        let job = f.ledger.load(&key_of(&s.order))?;
        assert_eq!(job["reason"], why);
        assert_eq!(job["attempt"], attempt);
        assert_eq!(job["cost"], attempt * 10);
        assert!(requests(&s)?.is_empty());
    }
    Ok(())
}

#[test]
fn a09_a10_each_durable_handoff_survives_restart_without_duplicate_requests() -> Result<()> {
    for (i, kind) in WRITES.into_iter().enumerate() {
        for cut in ["before", "consumed", "applied"] {
            let (s, f) = setup()?;
            let start = before(&s, &f, kind)?;
            let prepared = f.prepare(&start)?.unwrap();
            let job = if cut == "before" {
                start
            } else {
                f.consume(prepared)?
            };
            if cut == "applied" {
                send(&s, &f, kind)?
            }
            drop(f);
            let next = s.connect()?;
            let key = key_of(&s.order);
            let version = job["version"].as_u64().unwrap();
            let resumed = next.resume(&key, version, 1, |_| true)?;
            assert!(next.resume(&key, version, 1, |_| true).is_err());
            assert_eq!(next.submit(&s.order.to_string())?, resumed);
            assert_eq!(next.drive(&job)?, resumed);
            if cut == "consumed" {
                assert_eq!(resumed["phase"], "UNKNOWN");
                assert_eq!(requests(&s)?, WRITES[..i]);
                assert_eq!(remote(&s)?.ref_sha("main")?.unwrap(), s.order["base"]);
            } else {
                assert_eq!(resumed["phase"], "MERGED");
                assert_eq!(requests(&s)?, WRITES);
            }
        }
    }
    Ok(())
}

#[test]
fn a10_a16_concurrent_reads_consume_one_merge_right() -> Result<()> {
    let (s, f) = setup()?;
    let job = before(&s, &f, "merge")?;
    let other = s.connect()?;
    let a = f.prepare(&job)?.unwrap();
    let b = other.prepare(&job)?.unwrap();
    let issued = f.consume(a)?;
    assert!(other.consume(b)?.is_null());
    send(&s, &f, "merge")?;
    assert_eq!(f.drive(&issued)?["phase"], "MERGED");
    assert_eq!(requests(&s)?, WRITES);
    write_trace("concurrent", &f.ledger.trace(&key_of(&s.order))?)
}

#[test]
fn a13_a16_delayed_application_after_unknown_is_observed_without_retry() -> Result<()> {
    let (s, f) = setup()?;
    let job = before(&s, &f, "merge")?;
    let issued = f.consume(f.prepare(&job)?.unwrap())?;
    assert_eq!(f.drive(&issued)?["phase"], "UNKNOWN");
    send(&s, &f, "merge")?;
    let key = key_of(&s.order);
    s.now.set(s.now() + 5);
    assert_eq!(f.drive(&f.ledger.load(&key)?)?["phase"], "MERGED");
    assert_eq!(requests(&s)?, WRITES);
    write_trace("lost", &f.ledger.trace(&key)?)
}

#[test]
fn a50_lost_merge_blocks_another_approved_job_and_reconciles_without_resend() -> Result<()> {
    for expected in ["MERGED", "UNKNOWN", "INCIDENT"] {
        let (s, f) = setup()?;
        let key = key_of(&s.order);
        let ready = before(&s, &f, "merge")?;
        let issued = f.consume(f.prepare(&ready)?.context("PREPARE")?)?;
        send(&s, &f, "merge")?;
        let merge = remote(&s)?.ref_sha("main")?.context("MERGE")?;
        assert!(f.ledger.get("response", &format!("{key}/merge"))?.is_null());
        f.ledger.db.execute("UPDATE local_pulls SET repo=0", [])?;
        assert_eq!(f.drive(&issued)?["phase"], "UNKNOWN");
        drop(f);

        let f = s.connect()?;
        let auth = f.auth();
        let mut next = s.order.clone();
        next["workId"] = json!("PAGER-18");
        next["base"] = json!(merge);
        seed_proposal(&auth.gov(), &next, s.now())?;
        auth.approve(&seal(
            &s.maintainer,
            &auth.draft(&next, s.now() + 3600, &Value::Null)?,
        ))?;
        assert_eq!(f.submit(&next.to_string())?["phase"], "HELD");
        let blocked = f.ledger.load(&key_of(&next))?;
        assert_eq!(blocked["reason"], "OVERLAP");
        assert_eq!(blocked["attempt"], 0);
        assert_eq!(blocked["cost"], 0);
        assert_eq!(f.ledger.active(&auth.scope())?["id"], key);
        s.now.set(s.now() + 5);
        assert_eq!(f.drive(&f.ledger.load(&key)?)?["phase"], "UNKNOWN");
        if expected != "UNKNOWN" {
            f.ledger.db.execute(
                "UPDATE local_pulls SET repo=?",
                [s.order["repo"].as_u64().unwrap()],
            )?;
        }
        if expected == "INCIDENT" {
            f.ledger.db.execute(
                "UPDATE local_pulls SET data=json_set(data,'$.headRepo',999)",
                [],
            )?;
        }
        let final_state = f.reconcile(&key, |wait| s.now.set(s.now() + wait))?;
        assert_eq!(final_state["phase"], expected);
        assert_eq!(
            f.reconcile(&key, |_| panic!("unexpected poll"))?,
            final_state
        );
        assert_eq!(f.submit(&s.order.to_string())?, final_state);
        assert_eq!(requests(&s)?, WRITES);
        assert!(remote(&s)?.requests("PAGER-18")?.is_empty());
        let active = f.ledger.active(&auth.scope())?;
        let proposal = auth.gov().material(&s.order)?["proposal"].clone();
        let tracking = auth.gov().get(&proposal)?["tracking"].clone();
        assert_eq!(active.is_null(), expected != "UNKNOWN");
        assert_eq!(tracking.is_null(), expected != "MERGED");
        match expected {
            "MERGED" => assert_eq!(tracking["merge"], merge),
            "UNKNOWN" => {
                assert_eq!(active["pending"], "merge");
                assert!(active["nextPoll"].is_null());
                assert_eq!(f.ledger.last("notice", &key)?["action"], "READ_ONLY");
            }
            "INCIDENT" => assert_eq!(auth.current()?["state"], "SUSPENDED"),
            _ => unreachable!(),
        }
    }
    Ok(())
}

#[test]
fn a13_pending_operations_honor_retry_after_and_exhaust_the_poll_schedule() -> Result<()> {
    for after in [0, 8] {
        let (s, f) = setup()?;
        let ready = before(&s, &f, "publishStatus")?;
        let issued = f.consume(f.prepare(&ready)?.unwrap())?;
        let key = key_of(&s.order);
        f.ledger.put(
            "response",
            &format!("{key}/publishStatus"),
            &json!({"code":503,"retryAfter":after}),
        )?;
        let mut waited = Vec::new();
        let response = f.reconcile(&key, |seconds| {
            waited.push(seconds);
            s.now.set(s.now() + seconds)
        })?;
        assert_eq!(
            waited,
            if after == 0 {
                vec![5, 25, 90]
            } else {
                vec![8, 22, 90]
            }
        );
        assert_eq!(response["phase"], "UNKNOWN");
        assert_eq!(requests(&s)?, WRITES[..2]);
        let job = f.ledger.load(&key)?;
        assert_eq!(job["polls"], 4);
        assert!(job["nextPoll"].is_null());
        assert_eq!(job["pending"], issued["pending"]);
        assert_eq!(f.ledger.last("notice", &key)?["action"], "READ_ONLY");
        assert_eq!(f.observe(&job, true)?["phase"], "UNKNOWN");
    }
    Ok(())
}

#[test]
fn a14_audit_failure_rolls_back_the_operation_and_transition() -> Result<()> {
    let (s, f) = setup()?;
    let start = before(&s, &f, "createRef")?;
    let prepared = f.prepare(&start)?.unwrap();
    f.ledger.db.execute_batch(
        "CREATE TRIGGER broken BEFORE INSERT ON audit BEGIN SELECT RAISE(ABORT,'NO_AUDIT'); END",
    )?;
    assert!(
        f.consume(prepared)
            .unwrap_err()
            .to_string()
            .contains("NO_AUDIT")
    );
    assert!(
        f.ledger
            .get("operation", &format!("{}/createRef", key_of(&s.order)))?
            .is_null()
    );
    assert_eq!(f.ledger.load(&key_of(&s.order))?, start);
    assert!(requests(&s)?.is_empty());
    Ok(())
}

#[test]
fn a15_a30_follow_up_suspends_the_scope_but_preserves_the_confirmed_merge() -> Result<()> {
    let (s, f) = setup()?;
    let original = f.submit(&s.order.to_string())?;
    assert_eq!(original["phase"], "MERGED");
    s.now.set(s.now() + 1);
    f.follow_up(
        &key_of(&s.order),
        &json!({"met":false,"missed":true,"at":s.now(),"evidence":"ticket-12",
        "cause":"implementation","reproduction":"saved input","actual":"unexpected navigation"}),
    )?;
    assert_eq!(f.auth().current()?["state"], "SUSPENDED");
    assert_eq!(f.submit(&s.order.to_string())?, original);
    assert_eq!(requests(&s)?, WRITES);
    Ok(())
}

fn paid(s: &Simulation, f: &Factory) -> Result<Value> {
    let job = f.admit(&s.order.to_string())?["job"].clone();
    let patch = call(
        "workflow.reserve",
        &[
            job.clone(),
            s.config["runtime"].clone(),
            json!([]),
            json!(false),
        ],
    )?;
    f.ledger
        .atomic(|| f.ledger.save(&job, patch, "RESERVE", s.now(), json!({})))
}

#[test]
fn a05_interrupted_reservation_is_spent_and_old_worker_cannot_resume() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.start()?;
    let job = paid(&s, &f)?;
    let key = key_of(&s.order);
    let v = job["version"].as_u64().unwrap();
    assert_eq!(job["cost"], 10);
    let other = s.connect()?;
    assert!(other.resume(&key, v, 1, |_| false).is_err());
    let result = other.resume(&key, v, 1, |_| true)?;
    assert_eq!(result["phase"], "MERGED");
    assert_eq!(f.drive(&job)?, result);
    let latest = f.ledger.load(&key)?;
    assert_eq!(latest["cost"], 20);
    assert_eq!(latest["owner"], 2);
    assert_eq!(requests(&s)?, WRITES);
    Ok(())
}

#[test]
fn a27_idle_time_is_independent_of_logs_and_stops_only_the_affected_job() -> Result<()> {
    let (s, f) = setup()?;
    let job = paid(&s, &f)?;
    let sample = json!({"cpuSeconds":1,"memoryMiB":4,"log":"busy"});
    let key = key_of(&s.order);
    s.now
        .set(s.now() + s.config["profile"]["limits"]["idle"].as_u64().unwrap() - 1);
    assert_eq!(
        f.supervise(&key, &sample, |_| panic!("early stop"))?,
        "CONTINUE"
    );
    s.now.set(s.now() + 1);
    let called = Cell::new(false);
    assert_eq!(
        f.supervise(&key, &sample, |row| {
            assert_eq!(row["phase"], "BUILD");
            called.set(true);
            Ok(())
        })?,
        "HELD"
    );
    assert!(called.get());
    assert_eq!(f.drive(&job)?["phase"], "HELD");
    assert_eq!(f.auth().current()?["state"], "HEALTHY");
    assert!(requests(&s)?.is_empty());
    Ok(())
}

struct Faulty {
    sim: Rc<Simulation>,
    inner: Box<dyn Review>,
    fault: &'static str,
}

impl Review for Faulty {
    fn verify(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        let mut data = self.inner.verify(order, plan, candidate)?;
        let first = data["proof"]["reports"][0]["artifact"]
            .as_str()
            .unwrap()
            .to_string();
        match self.fault {
            "signature" => data["receipt"]["signature"] = json!("invalid"),
            "omitted" => {
                data["artifacts"].as_object_mut().unwrap().remove(&first);
            }
            "binding" => data["proof"]["binding"] = json!(digest(&json!("other"))),
            "self" => data["proof"]["verified"] = json!(true),
            "exit" => data["artifacts"][first]["exit"] = json!(1),
            "survived" => {
                let old = data["proof"]["mutations"][0]["artifact"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let mut revised = data["artifacts"]
                    .as_object_mut()
                    .unwrap()
                    .remove(&old)
                    .unwrap();
                revised["cases"] = json!([]);
                revised["outcome"] = json!("SURVIVED");
                let new_id = digest(&revised);
                data["artifacts"][&new_id] = revised;
                data["proof"]["mutations"][0]["artifact"] = json!(new_id);
                let index = data["proof"]["reports"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|r| r["id"] == "control")
                    .unwrap();
                let old = data["proof"]["reports"][index]["artifact"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                let mut control = data["artifacts"]
                    .as_object_mut()
                    .unwrap()
                    .remove(&old)
                    .unwrap();
                control["mutations"] = data["proof"]["mutations"].clone();
                let new_id = digest(&control);
                data["artifacts"][&new_id] = control;
                data["proof"]["reports"][index]["artifact"] = json!(new_id);
                data["receipt"] = seal(
                    &self.sim.verifier,
                    &receipt_for(plan, candidate, &data["proof"])?,
                );
            }
            _ => bail!("TIMEOUT"),
        }
        Ok(data)
    }
    fn read_receipt(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        self.inner.read_receipt(order, plan, candidate)
    }
}

#[test]
fn a06_a18_a19_invalid_evidence_or_a_signed_survivor_never_authorizes_a_write() -> Result<()> {
    for (fault, why) in [
        ("signature", "AUTHENTICATION"),
        ("omitted", "ARTIFACT"),
        ("binding", "BINDING"),
        ("self", "SELF_ATTESTATION"),
        ("exit", "ARTIFACT"),
        ("survived", "CAPABILITY"),
        ("timeout", "TIMEOUT"),
    ] {
        let (s, mut f) = setup()?;
        f.review = Box::new(Faulty {
            sim: s.clone(),
            inner: f.review,
            fault,
        });
        let response = f.submit(&s.order.to_string())?;
        let row = f.ledger.audit(response["auditRef"].as_str().unwrap())?;
        assert_eq!(row["phase"], "HELD");
        assert_eq!(row["attempt"], 1);
        assert_eq!(row["reason"], why, "{fault}");
        assert!(requests(&s)?.is_empty());
    }
    Ok(())
}

#[test]
fn a13_a14_mismatched_pr_stops_the_scope_and_preserves_the_actual_ref() -> Result<()> {
    let (s, f) = setup()?;
    let start = before(&s, &f, "createPR")?;
    let pending = f.publish(&start)?;
    let branch = format!(
        "refs/heads/swdf/{}/{}",
        s.order["repo"],
        s.order["workId"].as_str().unwrap()
    );
    crate::candidate_git::git(
        &s.dir.path().join("repo"),
        &[
            "update-ref",
            &branch,
            s.order["base"].as_str().unwrap(),
            start["candidate"]["head"].as_str().unwrap(),
        ],
        None,
    )?;
    let incident = f.drive(&pending)?;
    assert_eq!(incident["phase"], "INCIDENT");
    assert_eq!(f.auth().current()?["state"], "SUSPENDED");
    assert_eq!(s.connect()?.submit(&s.order.to_string())?, incident);
    assert_eq!(requests(&s)?, WRITES[..2]);
    assert_eq!(remote(&s)?.ref_sha("main")?.unwrap(), s.order["base"]);
    Ok(())
}

pub(super) struct Peer {
    pub(super) now: u64,
    pub(super) receipt: Value,
}
impl Services for Peer {
    fn now(&self) -> u64 {
        self.now
    }
    fn authorize(&self, _: &str, _: &str) -> Result<bool> {
        Ok(false)
    }
    fn reserve(&self, _: &Value) -> Result<bool> {
        bail!("UNEXPECTED_RESERVATION")
    }
    fn continuity(&self, _: &str, _: &str) -> Result<bool> {
        Ok(false)
    }
}
impl Review for Peer {
    fn verify(&self, _: &Value, _: &Value, _: &Value) -> Result<Value> {
        bail!("UNEXPECTED_VERIFICATION")
    }
    fn read_receipt(&self, _: &Value, _: &Value, _: &Value) -> Result<Value> {
        Ok(self.receipt.clone())
    }
}

#[test]
fn a01_a10_two_sqlite_connections_race_at_admission_and_issue() -> Result<()> {
    use std::sync::Barrier;
    let (s, f) = setup()?;
    let dir = s.dir.path().join("repo");
    let vault = s.vault();
    let now = s.now();
    let (order, config, keys) = (&s.order, &s.config, &s.keys);
    let peer = |receipt: Value| -> Result<Factory> {
        let candidate = Candidate::fixture(&dir, config, vec![])?;
        let github = Local::new(&dir, config, vault)?;
        Factory::connect(
            config.clone(),
            keys.clone(),
            candidate,
            Box::new(github),
            Box::new(Peer { now, receipt }),
            Rc::new(Peer {
                now,
                receipt: Value::Null,
            }),
        )
    };
    let barrier = Barrier::new(2);
    let first = std::thread::scope(|scope| -> Result<Value> {
        let mut handles = vec![];
        for _ in 0..2 {
            handles.push(scope.spawn(|| {
                let factory = peer(Value::Null);
                barrier.wait();
                factory?.admit(&order.to_string())
            }));
        }
        let a = handles.remove(0).join().unwrap()?;
        let b = handles.remove(0).join().unwrap()?;
        let (winner, other) = if a["job"].is_null() { (b, a) } else { (a, b) };
        assert_eq!(winner["job"]["phase"], "ADMITTED");
        assert_eq!(winner["job"]["auditRef"], other["result"]["auditRef"]);
        Ok(winner["job"].clone())
    })?;
    let mut job = f.verify(&f.build(&first, &json!([]), &json!({}))?)?;
    for _ in 0..3 {
        job = f.observe(&f.publish(&job)?, false)?;
    }
    let receipt = f.ledger.get("proof", job["proofRef"].as_str().unwrap())?["receipt"].clone();
    let race = || -> Result<Value> {
        let worker = peer(receipt.clone());
        let prepared = worker
            .as_ref()
            .ok()
            .and_then(|w| w.prepare(&job).ok().flatten());
        barrier.wait();
        let worker = worker?;
        let issued = worker.consume(prepared.context("PREPARE")?)?;
        if !issued.is_null() {
            let op = worker
                .ledger
                .get("operation", &format!("{}/merge", key_of(order)))?;
            worker.github.send(&op["request"], &|_| true)?;
        }
        Ok(issued)
    };
    let (a, b) = std::thread::scope(|scope| {
        let x = scope.spawn(race);
        let y = scope.spawn(race);
        (x.join().unwrap(), y.join().unwrap())
    });
    assert_ne!(a?.is_null(), b?.is_null());
    assert_eq!(f.drive(&f.ledger.load(&key_of(order))?)?["phase"], "MERGED");
    assert_eq!(requests(&s)?, WRITES);
    Ok(())
}
