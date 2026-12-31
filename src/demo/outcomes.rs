use super::tests::{before, requests, send, setup};
use super::*;

fn view(s: &Simulation, f: &Factory) -> Result<Value> {
    let key = key_of(&s.order);
    let response = f.client().readiness("demo", &key)?;
    assert_eq!(response["key"], key);
    assert_eq!(response["orderDigest"], digest(&s.order));
    assert_eq!(response["canRequestApproval"], false);
    assert_eq!(response["canAdmit"], false);
    assert_eq!(response["auditRef"], f.ledger.load(&key)?["auditRef"]);
    Ok(response)
}

#[test]
fn a65_preflight_stops_before_reservation_and_explains_the_audited_reason() -> Result<()> {
    let mut s = Simulation::load(false)?;
    let repo = s.dir.path().join("repo");
    std::fs::rename(&repo, s.dir.path().join("original"))?;
    let fixed = &s.answers[1]["changes"][0]["content"];
    s.order["base"] = init_fixture(&repo, &json!({"src/pager.ts":fixed}))?.into();
    let s = Rc::new(s);
    let f = s.start()?;
    let admitted = f.admit(&s.order.to_string())?;
    assert_eq!(admitted["job"]["phase"], "ADMITTED");
    assert_eq!(f.drive(&admitted["job"])?["phase"], "HELD");
    let info = view(&s, &f)?;
    let key = key_of(&s.order);
    let audit = f
        .client()
        .audit("demo", &key, info["auditRef"].as_str().context("AUDIT")?)?;
    assert_eq!(audit["attempt"], 0);
    assert_eq!(audit["cost"], 0);
    assert!(requests(&s)?.is_empty());
    assert_eq!(info["stage"], "JOB");
    assert_eq!(info["diagnostics"][0]["code"], "NOT_REPRODUCED");
    assert_eq!(info["diagnostics"][0]["code"], audit["reason"]);
    assert_eq!(info["diagnostics"][0]["rule"], "R03");
    assert_eq!(info["nextAction"]["code"], "REVIEW");
    assert_eq!(info["nextAction"]["actor"], "maintainer");
    assert_eq!(info["nextAction"], audit["nextAction"]);
    Ok(())
}

#[test]
fn a65_lost_merge_response_hands_off_after_four_queries_without_resending() -> Result<()> {
    let (s, f) = setup()?;
    let key = key_of(&s.order);
    let ready = before(&s, &f, "merge")?;
    let issued = f.consume(f.prepare(&ready)?.context("PREPARE")?)?;
    send(&s, &f, "merge")?;
    f.ledger.db.execute("UPDATE local_pulls SET repo=0", [])?;
    assert_eq!(f.drive(&issued)?["phase"], "UNKNOWN");
    let pending = view(&s, &f)?;
    assert_eq!(pending["diagnostics"][0]["code"], "PENDING_OPERATION");
    assert_eq!(pending["nextAction"]["actor"], "host");
    assert_eq!(pending["nextAction"]["code"], "RECONCILE");
    assert_eq!(pending["nextAction"]["nextAt"], s.now() + 5);
    drop(f);

    let f = s.connect()?;
    f.reconcile(&key, |seconds| s.now.set(s.now() + seconds))?;
    let unknown = view(&s, &f)?;
    let job = f.ledger.load(&key)?;
    assert_eq!(job["polls"], 4);
    assert_eq!(unknown["phase"], "UNKNOWN");
    assert_eq!(unknown["nextAction"]["code"], "MANUAL_INQUIRY");
    assert_eq!(unknown["nextAction"]["actor"], "maintainer");
    assert!(unknown["nextAction"].get("nextAt").is_none());
    let audit = f
        .client()
        .audit("demo", &key, unknown["auditRef"].as_str().context("AUDIT")?)?;
    assert_eq!(audit["nextAction"], unknown["nextAction"]);
    f.ledger.db.execute(
        "UPDATE local_pulls SET repo=?",
        [s.order["repo"].as_u64().context("REPO")?],
    )?;
    assert!(f.observe(&job, false)?.is_null());
    assert_eq!(f.observe(&job, true)?["phase"], "MERGED");
    assert_eq!(
        requests(&s)?,
        ["createRef", "createPR", "publishStatus", "merge"]
    );
    assert_eq!(view(&s, &f)?["outcome"], "WAIT");
    Ok(())
}

fn report(now: u64, met: bool, missed: bool) -> Value {
    json!({"at":now,"met":met,"missed":missed,"evidence":"pager-result"})
}

#[test]
fn a66_success_unmet_conflict_and_late_miss_never_reopen_the_merge() -> Result<()> {
    for met in [true, false] {
        let (s, f) = setup()?;
        let key = key_of(&s.order);
        let merge = f.submit(&s.order.to_string())?;
        let waiting = view(&s, &f)?;
        assert_eq!(waiting["stage"], "OUTCOME");
        assert_eq!(waiting["phase"], "MERGED");
        assert_eq!(waiting["outcome"], "WAIT");
        assert_eq!(waiting["nextAction"]["code"], "OBSERVE");
        assert!(waiting["observation"]["owner"].is_string());
        let deadline = waiting["observation"]["deadline"]
            .as_u64()
            .context("DEADLINE")?;
        assert_eq!(waiting["nextAction"]["nextAt"], deadline);
        assert_eq!(f.supervise_outcome(&key, s.now())?, Some(deadline));

        let first = report(s.now(), met, false);
        let saved = f.follow_up(&key, &first)?;
        assert_eq!(f.follow_up(&key, &first)?, saved);
        let info = view(&s, &f)?;
        assert_eq!(info["outcome"], if met { "OBSERVED" } else { "REEVALUATE" });
        assert_eq!(
            info["nextAction"]["code"],
            if met { "CLOSE" } else { "REPROPOSE" }
        );
        assert_eq!(f.supervise_outcome(&key, s.now())?, None);
        assert_eq!(f.submit(&s.order.to_string())?, merge);
        assert_eq!(requests(&s)?.len(), 4);
        f.follow_up(&key, &report(s.now(), !met, false))?;
        let conflict = view(&s, &f)?;
        assert_eq!(conflict["outcome"], "REVIEW");
        assert_eq!(conflict["nextAction"]["actor"], "maintainer");
        let expanded = json!(["src/pager.ts", "src/search.ts"]);
        let holds =
            f.auth()
                .gov()
                .expansion(&f.auth().scope(), "navigation", &expanded, s.now())?;
        assert_eq!(holds["decision"], "HELD");
        assert_eq!(holds["holds"][0]["reason"], "CONFLICT");

        s.now.set(deadline + 10);
        f.follow_up(&key, &report(s.now(), false, true))?;
        f.follow_up(&key, &report(s.now(), true, false))?;
        let stopped = view(&s, &f)?;
        assert_eq!(stopped["outcome"], "SUSPENDED");
        assert_eq!(stopped["nextAction"]["code"], "STOP");
        assert_eq!(f.auth().current()?["state"], "SUSPENDED");
        assert_eq!(stopped["auditRef"], merge["auditRef"]);
        assert_eq!(requests(&s)?.len(), 4);
    }
    Ok(())
}

#[test]
fn a66_read_only_deadline_matches_supervision_and_late_reports_do_not_clear_it() -> Result<()> {
    let (s, f) = setup()?;
    let key = key_of(&s.order);
    f.submit(&s.order.to_string())?;
    let deadline = view(&s, &f)?["observation"]["deadline"]
        .as_u64()
        .context("DEADLINE")?;
    s.now.set(deadline);
    let due = view(&s, &f)?;
    assert_eq!(due["outcome"], "NO_EXPANSION");
    assert_eq!(due["nextAction"]["code"], "LIMIT_SCOPE");
    let db = Ledger::read_only(s.vault())?;
    let auth = Authority {
        ledger: &db,
        ..f.auth()
    };
    let expanded = json!(["src/pager.ts", "src/search.ts"]);
    let preview = db.snapshot(|| {
        auth.gov()
            .expansion(&auth.scope(), "navigation", &expanded, s.now())
    })?;
    assert_eq!(preview["decision"], "HELD");
    assert_eq!(preview["holds"][0]["reason"], "OVERDUE");
    assert_eq!(auth.gov().accepted(&s.order)?["observations"], json!([]));
    assert_eq!(f.supervise_outcome(&key, s.now())?, None);
    assert_eq!(f.supervise_outcome(&key, s.now())?, None);
    assert_eq!(
        f.auth()
            .gov()
            .expansion(&auth.scope(), "navigation", &expanded, s.now())?,
        preview
    );
    assert_eq!(
        auth.gov().accepted(&s.order)?["observations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    f.follow_up(&key, &report(deadline - 1, true, false))?;
    assert_eq!(view(&s, &f)?, due);
    Ok(())
}
