use super::tests::{Peer, requests};
use super::*;
use crate::governance::{array, prepare_proposal};

fn adopt(s: &Simulation, f: &Factory, order: &Value) -> Result<()> {
    let gov = f.auth().gov();
    let p = prepare_proposal(&gov, order, s.now())?;
    gov.submit(&p)?;
    let assessment = f.review_proposal(p["id"].as_str().unwrap(), 1, Some(&order.to_string()))?;
    assert_eq!(assessment["status"], "READY", "{assessment}");
    assert_eq!(
        gov.decide(
            &json!({"id":p["id"],"version":1,"owner":"owner","reason":"reviewed",
        "at":s.now(),"decision":"ACCEPT","order":order})
        )?,
        "REFER_TO_R01"
    );
    Ok(())
}

fn proposed() -> Result<(Rc<Simulation>, Factory)> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.connect()?;
    s.qualify(&f)?;
    adopt(&s, &f, &s.order)?;
    Ok((s, f))
}

fn pending(s: &Simulation, f: &Factory, valid_for: u64) -> Result<Value> {
    let id = key_of(&s.order);
    let poll = f.poll_individual(30, s.now() + valid_for, |_| false)?;
    let data = f.approval_request(&id)?;
    assert_eq!(data["start"], "onApproval", "{poll}");
    assert_eq!(data["order"], s.order);
    assert_eq!(poll["assessments"][0]["nextAction"]["code"], "REVIEW");
    assert!(f.ledger.load(&id)?.is_null());
    assert!(requests(s)?.is_empty());
    Ok(seal(&s.maintainer, &data))
}

#[test]
fn a55_attach_revise_and_adopt_only_the_reviewed_draft() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.connect()?;
    s.qualify(&f)?;
    let gov = f.auth().gov();
    let p = prepare_proposal(&gov, &s.order, s.now())?;
    gov.submit(&p)?;
    let id = p["id"].as_str().unwrap();
    assert_eq!(
        gov.proposal_readiness(id, 1)?["diagnostics"][0]["code"],
        "ORDER_REQUIRED"
    );
    let initial = f.review_proposal(id, 1, None)?;
    assert_eq!(initial["nextAction"]["code"], "ADD_ORDER");
    let mut wrong = s.order.clone();
    wrong["files"] = json!(["src/unlisted.ts"]);
    let attached = f.review_proposal(id, 1, Some(&wrong.to_string()))?;
    assert_eq!(attached["diagnostics"][0]["code"], "FILE_NOT_ALLOWED");
    let decision = json!({"id":id,"version":1,"owner":"owner","reason":"reviewed",
        "at":s.now(),"decision":"ACCEPT","order":s.order});
    assert_eq!(gov.decide(&decision)?, "CONFLICT");
    let original = attached["draftRef"].as_str().unwrap();
    gov.revise_proposal(id, 1, original, &s.order.to_string())?;
    assert!(
        gov.revise_proposal(id, 1, original, &wrong.to_string())
            .is_err()
    );
    let result = f.poll_individual(10, s.now() + 100, |_| false)?;
    assert_eq!(result["assessments"][0]["stage"], "ADOPTION");
    assert_eq!(result["assessments"][0]["status"], "READY");
    assert!(
        f.ledger
            .last("individualRequest", &key_of(&s.order))?
            .is_null()
    );
    assert_eq!(gov.decide(&decision)?, "REFER_TO_R01");
    let signed = pending(&s, &f, 100)?;
    f.poll_individual(10, s.now() + 300, |_| false)?;
    assert_eq!(f.approval_request(&key_of(&s.order))?, signed["data"]);
    assert_eq!(
        array(&f.ledger.history("individualRequest", &key_of(&s.order))?).len(),
        1
    );
    Ok(())
}

#[test]
fn a59_only_an_explicit_signed_start_can_queue_work() -> Result<()> {
    let (s, f) = proposed()?;
    let signature = pending(&s, &f, 300)?;
    let id = key_of(&s.order);
    assert!(f.auth().approve(&signature).is_err());
    assert!(f.approve_and_queue(&signature["data"]).is_err());
    let mut altered = signature["data"].clone();
    altered["expiresAt"] = json!(s.now() + 100);
    assert!(f.approve_and_queue(&seal(&s.maintainer, &altered)).is_err());
    assert!(f.ledger.get("approval", &id)?.is_null());
    f.approve_and_queue(&signature)?;
    assert_eq!(f.submit(&s.order.to_string())?["phase"], "WAIT");
    assert!(f.ledger.load(&id)?.is_null());
    let result = f.poll_individual(10, s.now() + 100, |_| false)?;
    assert_eq!(result["assessments"][0]["stage"], "OUTCOME", "{result}");
    assert_eq!(f.ledger.load(&id)?["phase"], "MERGED");
    assert_eq!(requests(&s)?.len(), 4);
    let gov = f.auth().gov();
    let proposal = crate::governance::key(&gov.decision_for(&id)?);
    f.follow_up(
        &id,
        &json!({"at":s.now(),"met":true,"missed":false,"evidence":"pager-result"}),
    )?;
    let outcome = f.client().readiness("demo", &id)?;
    assert_eq!(outcome["outcome"], "OBSERVED");
    let rows = f.ledger.history("readiness", &proposal)?;
    assert!(array(&rows).iter().any(|r| r["canRequestApproval"] == true));
    assert!(array(&rows).iter().any(|r| r["canAdmit"] == true));
    super::tests::write_trace(
        "individual",
        &json!([
            rows,
            f.ledger.history("individualRequest", &id)?,
            f.ledger.get("individualReady", &id)?,
            f.ledger.history("individualQueue", &f.auth().scope())?,
            f.ledger.trace(&id)?,
            outcome
        ]),
    )?;
    let (s, f) = proposed()?;
    let old = f.auth().draft(&s.order, s.now() + 300, &Value::Null)?;
    let legacy = seal(&s.maintainer, &old);
    assert!(f.approve_and_queue(&legacy).is_err());
    f.auth().approve(&legacy)?;
    f.poll_individual(10, s.now() + 100, |_| false)?;
    assert!(f.ledger.load(&key_of(&s.order))?.is_null());
    assert_eq!(f.admit(&s.order.to_string())?["job"]["phase"], "ADMITTED");
    Ok(())
}

#[test]
fn a59_rejected_signature_is_not_reissued_or_replayed() -> Result<()> {
    let (s, f) = proposed()?;
    let signed = pending(&s, &f, 100)?;
    let id = key_of(&s.order);
    f.reject_approval(&id, &digest(&signed["data"]))?;
    let poll = f.poll_individual(10, s.now() + 100, |_| false)?;
    assert_eq!(
        poll["assessments"][0]["diagnostics"][0]["code"],
        "APPROVAL_REJECTED"
    );
    assert!(f.approve_and_queue(&signed).is_err());
    assert!(f.approval_request(&id)?.is_null());
    Ok(())
}

#[test]
fn a60_failed_commit_rolls_back_then_restart_recovers_once_without_a_hint() -> Result<()> {
    let (s, f) = proposed()?;
    let signed = pending(&s, &f, 100)?;
    let db = &f.ledger;
    let id = key_of(&s.order);
    db.db.execute_batch("CREATE TEMP TRIGGER simulate_failure BEFORE INSERT ON events WHEN NEW.kind='individualQueue'
        BEGIN SELECT RAISE(ABORT,'SIMULATED_FAULT'); END;")?;
    assert!(f.approve_and_queue(&signed).is_err());
    assert!(db.get("approval", &id)?.is_null());
    assert!(db.get("individualReady", &id)?.is_null());
    assert!(db.last("epoch", &f.auth().scope())?.is_null());
    db.db.execute_batch("DROP TRIGGER simulate_failure")?;
    f.approve_and_queue(&signed)?;
    drop(f);
    let f = s.connect()?;
    s.now.set(s.now() + 30);
    f.poll_individual(30, s.now() + 300, |_| false)?;
    f.approve_and_queue(&signed)?;
    f.poll_individual(30, s.now() + 300, |_| false)?;
    assert_eq!(f.ledger.load(&id)?["phase"], "MERGED");
    assert_eq!(
        array(&f.ledger.trace(&id)?)
            .iter()
            .filter(|r| r["event"] == "ADMIT")
            .count(),
        1
    );
    assert_eq!(
        array(&f.ledger.history("individualQueue", &f.auth().scope())?).len(),
        1
    );
    assert_eq!(requests(&s)?.len(), 4);
    Ok(())
}

#[test]
fn a60_two_hosts_admit_only_once_and_recover_after_admission() -> Result<()> {
    let (s, f) = proposed()?;
    f.approve_and_queue(&pending(&s, &f, 300)?)?;
    let (config, keys, order, now, vault) = (&s.config, &s.keys, &s.order, s.now(), s.vault());
    let dir = s.dir.path().join("repo");
    let barrier = std::sync::Barrier::new(2);
    let worker = || -> Result<Value> {
        let peer = || Peer {
            now,
            receipt: Value::Null,
        };
        let f = Factory::connect(
            config.clone(),
            keys.clone(),
            Candidate::fixture(&dir, config, vec![])?,
            Box::new(Local::new(&dir, config, vault)?),
            Box::new(peer()),
            Rc::new(peer()),
        )?;
        let checked = f.read_queued(order);
        barrier.wait();
        f.commit_admission(checked?)
    };
    std::thread::scope(|scope| -> Result<()> {
        let first = scope.spawn(worker);
        let second = scope.spawn(worker);
        let jobs = [first.join().unwrap()?, second.join().unwrap()?];
        assert_eq!(
            jobs.iter()
                .filter(|j| j["job"]["phase"] == "ADMITTED")
                .count(),
            1
        );
        Ok(())
    })?;
    let key = key_of(order);
    assert_eq!(array(&f.ledger.trace(&key)?).len(), 1);
    f.poll_individual(10, now + 300, |_| false)?;
    assert_eq!(f.ledger.load(&key)?["phase"], "ADMITTED");
    f.poll_individual(10, now + 300, |_| true)?;
    assert_eq!(f.ledger.load(&key)?["phase"], "MERGED");
    Ok(())
}

#[test]
fn a61_new_epoch_requires_a_fresh_signature_and_keeps_other_approvals() -> Result<()> {
    let (s, f) = proposed()?;
    let signed = pending(&s, &f, 300)?;
    let mut other = s.order.clone();
    other["workId"] = json!("PAGER-18");
    let auth = f.auth();
    seed_proposal(&auth.gov(), &other, s.now())?;
    let legacy = auth.draft(&other, s.now() + 100, &Value::Null)?;
    auth.approve(&seal(&s.maintainer, &legacy))?;
    assert!(f.approve_and_queue(&signed).is_err());
    assert!(f.approval_request(&key_of(&s.order))?.is_null());
    let current = pending(&s, &f, 300)?;
    assert_ne!(
        signed["data"]["plan"]["epoch"],
        current["data"]["plan"]["epoch"]
    );
    f.approve_and_queue(&current)?;
    assert_eq!(auth.approval(&other)?, legacy);
    assert!(f.ledger.get("revoked", &key_of(&other))?.is_null());
    Ok(())
}

fn move_head(s: &Simulation) -> Result<()> {
    use crate::candidate_git::git;
    let repo = s.dir.path().join("repo");
    let tree = git(&repo, &["write-tree"], None)?;
    let head = git(
        &repo,
        &["commit-tree", tree.trim(), "-p", "HEAD"],
        Some(b"new base\n"),
    )?;
    git(&repo, &["update-ref", "refs/heads/main", head.trim()], None)?;
    Ok(())
}

#[test]
fn a61_moved_base_blocks_signature_and_expires_queued_order() -> Result<()> {
    for queued in [false, true] {
        let (s, f) = proposed()?;
        let envelope = pending(&s, &f, 100)?;
        let key = key_of(&s.order);
        if queued {
            f.approve_and_queue(&envelope)?;
        }
        move_head(&s)?;
        if !queued {
            assert!(f.approve_and_queue(&envelope).is_err());
        }
        let result = f.poll_individual(10, s.now() + 100, |_| false)?;
        let job = f.ledger.load(&key)?;
        if queued {
            assert_eq!(job["phase"], "HELD");
            assert_eq!(job["attempt"], 0);
            assert_eq!(job["cost"], 0);
            assert!(!f.ledger.get("revoked", &key)?.is_null());
        } else {
            assert!(job.is_null());
            assert!(f.approval_request(&key)?.is_null());
        }
        assert_eq!(
            result["assessments"][0]["diagnostics"][0]["code"], "BASE_MISMATCH",
            "{result}"
        );
        assert!(requests(&s)?.is_empty());
    }
    Ok(())
}

#[test]
fn a61_a62_busy_waits_without_a_job_and_deadline_is_inclusive_even_after_restart() -> Result<()> {
    let (s, f) = proposed()?;
    let id = key_of(&s.order);
    let scope = f.auth().scope();
    let signed = pending(&s, &f, 10)?;
    f.ledger
        .append("slot", &scope, &json!({"key":"101/OTHER"}))?;
    let view = f.approve_and_queue(&signed)?;
    assert_eq!(view["status"], "WAIT");
    assert_eq!(view["diagnostics"][0]["code"], "BUSY");
    let deadline = s.now() + 10;
    for _ in 0..3 {
        s.now.set(s.now() + 1);
        let poll = f.poll_individual(30, s.now() + 3600, |_| false)?;
        assert_eq!(poll["next"], deadline);
        assert!(f.ledger.load(&id)?.is_null());
    }
    s.now.set(deadline);
    f.poll_individual(30, s.now() + 3600, |_| false)?;
    drop(f);
    let f = s.connect()?;
    f.ledger.append("slot", &scope, &json!({"key":null}))?;
    f.poll_individual(30, s.now() + 3600, |_| false)?;
    let job = f.ledger.load(&id)?;
    assert_eq!(job["phase"], "HELD");
    assert_eq!(job["attempt"], 0);
    assert_eq!(job["cost"], 0);
    assert!(!f.ledger.get("revoked", &id)?.is_null());
    assert!(requests(&s)?.is_empty());
    let mut replacement = s.order.clone();
    replacement["workId"] = json!("PAGER-NEW");
    let auth = f.auth();
    let gov = auth.gov();
    let mut p = prepare_proposal(&gov, &replacement, s.now())?;
    p["source"] = s.order["workId"].clone();
    gov.submit(&p)?;
    gov.review_proposal(p["id"].as_str().unwrap(), 1, Some(&replacement.to_string()))?;
    assert_eq!(
        gov.decide(
            &json!({"id":p["id"],"version":1,"decision":"ACCEPT","owner":"owner",
        "reason":"new base","at":s.now(),"order":replacement})
        )?,
        "REFER_TO_R01"
    );
    f.poll_individual(30, s.now() + 100, |_| false)?;
    let plan = f.approval_request(&key_of(&replacement))?;
    assert_eq!(plan["previous"], id);
    f.approve_and_queue(&seal(&s.maintainer, &plan))?;
    Ok(())
}

#[test]
fn a61_revocation_after_read_and_qualification_lapse_cannot_start_a_job() -> Result<()> {
    for lapse in [false, true] {
        let (s, f) = proposed()?;
        let id = key_of(&s.order);
        let signed = pending(&s, &f, 7200)?;
        assert_eq!(signed["data"]["expiresAt"], s.now() + 3600);
        f.approve_and_queue(&signed)?;
        let read = f.read_queued(&s.order)?;
        let peer = s.connect()?;
        if lapse {
            s.now.set(s.now() + 120);
            let snapshot = f.auth().current()?;
            let view = f.client().readiness("demo", &id)?;
            assert_eq!(view["diagnostics"][0]["code"], "QUALIFICATION", "{view}");
            assert_eq!(snapshot, f.auth().current()?);
        } else {
            peer.auth().revoke(&s.order, "WITHDRAWN")?;
        }
        assert_eq!(f.commit_admission(read)?["result"]["phase"], "HELD");
        let job = peer.ledger.load(&id)?;
        assert_eq!(job["cost"], 0);
        assert_eq!(job["attempt"], 0);
        assert!(!peer.ledger.get("revoked", &id)?.is_null());
        assert!(requests(&s)?.is_empty());
        if lapse {
            assert_eq!(peer.auth().current()?["state"], "UNKNOWN");
        }
    }
    Ok(())
}

#[test]
fn a61_newer_head_evidence_wins_and_restart_rechecks_before_spending() -> Result<()> {
    for already_admitted in [false, true] {
        let (s, f) = proposed()?;
        f.approve_and_queue(&pending(&s, &f, 100)?)?;
        let id = key_of(&s.order);
        let peer = s.connect()?;
        let checked = f.read_queued(&s.order)?;
        if already_admitted {
            assert_eq!(f.commit_admission(checked)?["job"]["phase"], "ADMITTED");
            move_head(&s)?;
            peer.poll_individual(20, s.now() + 100, |_| true)?;
        } else {
            move_head(&s)?;
            peer.refresh_target(&s.order)?;
            crate::candidate_git::git(
                &s.dir.path().join("repo"),
                &[
                    "update-ref",
                    "refs/heads/main",
                    s.order["base"].as_str().unwrap(),
                ],
                None,
            )?;
            peer.refresh_target(&s.order)?;
            assert_eq!(f.commit_admission(checked)?["result"]["phase"], "HELD");
        }
        let job = peer.ledger.load(&id)?;
        assert_eq!(job["reason"], "BASE_MISMATCH");
        assert_eq!(job["cost"], 0);
        assert_eq!(job["attempt"], 0);
        assert!(requests(&s)?.is_empty());
    }
    Ok(())
}

#[test]
fn a61_revised_adoption_closes_only_the_superseded_proposal() -> Result<()> {
    for queued in [false, true] {
        let (s, f) = proposed()?;
        let signed = pending(&s, &f, 100)?;
        if queued {
            f.approve_and_queue(&signed)?;
        }
        let gov = f.auth().gov();
        let first = gov.material(&s.order)?;
        let mut next = first["proposal"].clone();
        next["version"] = 2.into();
        next["previous"] = 1.into();
        gov.plan_experiment(&next, &first["plan"])?;
        gov.submit(&next)?;
        let mut order = s.order.clone();
        order["workId"] = json!("PAGER-19");
        let id = next["id"].as_str().unwrap();
        f.review_proposal(id, 2, Some(&order.to_string()))?;
        assert_eq!(
            gov.decide(
                &json!({"id":id,"version":2,"order":order,"owner":"owner","at":s.now(),
            "decision":"ACCEPT","reason":"revised order"})
            )?,
            "REFER_TO_R01"
        );
        if !queued {
            assert!(f.approve_and_queue(&signed).is_err());
        }
        f.poll_individual(30, s.now() + 100, |_| false)?;
        let old = f.ledger.load(&key_of(&s.order))?;
        if queued {
            assert_eq!(old["phase"], "HELD");
            assert_eq!(old["attempt"], 0);
        } else {
            assert!(old.is_null());
        }
        assert!(!f.approval_request(&key_of(&order))?.is_null());
        assert!(requests(&s)?.is_empty());
    }
    Ok(())
}
