use super::super::intake::winner;
use super::*;

fn reserve(worker: &Worker, p: &Value) -> Result<(String, Value)> {
    let s = worker.intake(p)?;
    worker.save_intake(p, &s)?;
    let key = worker
        .claim(
            p,
            &s,
            winner(array(&s["candidates"])).context("NO_SELECTION")?,
        )?
        .context("BUSY")?;
    let a = worker.primary().ledger.get("assignment", &key)?;
    Ok((key, a))
}

#[test]
fn a39_two_real_git_merges_are_observed_before_idle() -> Result<()> {
    #[cfg(unix)]
    let log = Worker::run_profile(
        std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/examples/typescript/local.json"
        )),
        None,
    )?;
    #[cfg(not(unix))]
    let log = run_local()?;
    let cycles = &log["cycles"];
    for (i, profile, impact) in [(0, "listing", 12), (1, "search", 5)] {
        let cycle = &cycles[i];
        let selected = &cycle["candidates"][0];
        assert_eq!(selected["profile"], profile);
        assert_eq!(selected["impact"], impact);
        assert_eq!(selected["rank"], 1);
        assert_eq!(selected["selected"], true);
        assert_eq!(cycle["attempt"], 2);
        let outcome = &log["observations"][i];
        assert_eq!(outcome["merge"], cycle["merge"]);
        assert!(number(&outcome["confirmedAt"]) <= number(&outcome["observedAt"]));
        assert!(number(&outcome["observedAt"]) <= number(&outcome["receivedAt"]));
        assert!(number(&outcome["receivedAt"]) < number(&outcome["deadline"]));
    }
    assert_eq!(cycles[0]["candidates"][1]["rank"], 2);
    assert_eq!(cycles[1]["candidates"][1]["reason"], "PROCESSED");
    assert_eq!(array(&cycles[2]["candidates"]).len(), 2);
    for item in array(&cycles[2]["candidates"]) {
        assert_eq!(item["reason"], "PROCESSED");
        assert_eq!(item["selected"], false);
        assert!(item["rank"].is_null());
    }
    assert_eq!(log["usage"], json!({"count":2,"spent":40,"reserved":0}));
    Ok(())
}

#[cfg(unix)]
#[test]
fn delegated_profile_only_starts_the_current_signed_permission() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, mut permit) = lab.setup()?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("worker.json");
    for profile in [
        include_str!("../../../examples/typescript/local.json"),
        include_str!("../../../examples/rust/swdf.json"),
    ] {
        std::fs::write(&path, profile)?;
        assert_eq!(
            worker.tick_profile(&path).unwrap_err().to_string(),
            "HOST_PROFILE"
        );
    }

    let write_profile = |p: &Value| -> Result<()> {
        let profile = json!({"kind":"typescript","mode":"delegated","delegation":digest(p)});
        std::fs::write(&path, serde_json::to_vec(&profile)?)?;
        Ok(())
    };
    worker.activate(&lab.sign(&permit), &Value::Null)?;
    write_profile(&permit)?;
    permit["version"] = 2.into();
    worker.activate(&lab.sign(&permit), &Value::Null)?;
    assert_eq!(
        worker.tick_profile(&path).unwrap_err().to_string(),
        "STALE_DELEGATION"
    );
    let ledger = &worker.primary().ledger;
    assert!(ledger.last("started", string(&permit["scope"])?)?.is_null());
    assert!(ledger.last("usage", &digest(&permit))?.is_null());

    write_profile(&permit)?;
    let tick = worker.tick_profile(&path)?;
    assert_eq!(tick["result"], "MERGED", "{tick}");
    assert_eq!(tick["profile"], "listing");
    assert_eq!(ledger.last("usage", &digest(&permit))?["count"], 1);
    Ok(())
}

#[test]
fn a41_cancellation_after_selection_or_admission_survives_restart() -> Result<()> {
    for admitted in [false, true] {
        let lab = Lab::new()?;
        let (w, p) = lab.setup()?;
        let permit = lab.sign(&p);
        w.activate(&permit, &Value::Null)?;
        let (key, a) = reserve(&w, &p)?;
        let f = w.primary();
        if admitted {
            w.authorize(&p, f, &key, &a)?;
            let order = &a["decision"]["order"];
            let job = f.admit_as(&order.to_string(), true)?;
            assert_eq!(job["job"]["phase"], "ADMITTED");
        }
        w.cancel("OPERATOR")?;
        drop(w);
        let w = lab.open()?;
        assert!(w.activate(&permit, &Value::Null).is_err());
        assert_eq!(w.tick()?["result"], "HELD");
        let job = w.primary().ledger.load(&key)?;
        assert!(job.is_null() || job["phase"] == "HELD" && job["attempt"] == 0);
        assert!(
            lab.remote()?
                .requests(string(&a["decision"]["order"]["workId"])?)?
                .is_empty()
        );
        assert_eq!(
            w.primary().ledger.last("usage", &digest(&p))?["reserved"],
            0
        );
    }
    Ok(())
}

#[test]
fn a41_a_consumed_right_is_read_only_after_revocation() -> Result<()> {
    for consumed in [false, true] {
        let lab = Lab::new()?;
        let (w, p) = lab.setup()?;
        w.activate(&lab.sign(&p), &Value::Null)?;
        let (key, a) = reserve(&w, &p)?;
        let f = w.primary();
        w.authorize(&p, f, &key, &a)?;
        let order = &a["decision"]["order"];
        let mut job = f.admit_as(&order.to_string(), true)?["job"].take();
        job = f.build(&job, &json!([]), &json!({}))?;
        for _ in 0..2 {
            job = f.verify(&job)?;
            if job["phase"] == "PUBLISHING" {
                break;
            }
        }
        let prepared = f.prepare(&job)?.context("PREPARE")?;
        if consumed {
            let issued = f.consume(prepared)?;
            assert_eq!(issued["pending"], "createRef");
            w.cancel("OPERATOR")?;
            assert_eq!(lab.open()?.tick()?["result"], "RECONCILE");
            assert!(f.ledger.load(&key)?["pending"] == "createRef");
        } else {
            w.cancel("OPERATOR")?;
            assert_eq!(f.consume(prepared)?["phase"], "HELD");
        }
        assert!(
            lab.remote()?
                .requests(string(&order["workId"])?)?
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn a46_only_a_matching_independent_signature_can_start_the_selected_order() -> Result<()> {
    let lab = Lab::new()?;
    let (w, p) = lab.setup()?;
    w.activate(&lab.sign(&p), &Value::Null)?;
    let (key, a) = reserve(&w, &p)?;
    let f = w.primary();
    let s = &lab.sites["listing"];
    let decision = &a["decision"];
    let raw = decision["order"].to_string();
    for key in [&s.verifier, &s.maintainer, &lab.source] {
        assert!(f.auth().gov().delegated(&seal(key, decision)).is_err());
    }
    let mut wrong = decision.clone();
    wrong["order"]["workId"] = "other".into();
    assert!(
        f.auth()
            .gov()
            .delegated(&seal(&lab.authorizer, &wrong))
            .is_err()
    );
    assert!(f.auth().gov().decide(decision).is_err());
    assert!(f.admit(&raw).is_err());
    assert!(f.ledger.load(&key)?.is_null());
    lab.readings.borrow_mut()["claimed"] = json!(["listing"]);
    assert!(w.authorize(&p, f, &key, &a).is_err());
    assert!(f.ledger.get("approval", &key)?.is_null());
    lab.readings.borrow_mut()["claimed"] = json!([]);
    w.authorize(&p, f, &key, &a)?;
    let approval = f.ledger.get("approval", &key)?;
    let mut automatic = approval["data"].clone();
    automatic["start"] = "onApproval".into();
    assert!(verify_approval(&f.auth(), &seal(&lab.authorizer, &automatic), s.now.get()).is_err());
    let mut changed = approval["data"].clone();
    changed["order"]["base"] = "f".repeat(40).into();
    assert!(verify_approval(&f.auth(), &seal(&lab.authorizer, &changed), s.now.get()).is_err());
    assert!(f.admit(&raw).is_err());
    assert_eq!(f.admit_as(&raw, true)?["job"]["phase"], "ADMITTED");
    assert!(f.admit_as(&raw, true)?["job"].is_null());
    Ok(())
}

#[test]
fn a46_authorizer_rejects_an_incomplete_or_changed_snapshot_at_signing() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, p) = lab.setup()?;
    worker.activate(&lab.sign(&p), &Value::Null)?;
    let (_, a) = reserve(&worker, &p)?;
    let authorize = || lab.authorize(&p, &a["selection"], &a["decision"]);
    let original = lab.readings.borrow().clone();
    let mut conflict = original["records"][0].clone();
    conflict["ref"] = "metrics/other".into();
    let mut records = original["records"].clone();
    records.as_array_mut().unwrap().insert(0, conflict);
    for (field, value) in [
        ("complete", json!(false)),
        ("terminal", json!(false)),
        ("until", json!(number(&p["issuedAt"]) + 1)),
        ("claimed", json!([null])),
        ("ids", json!([])),
        ("records", records),
        ("claimed", json!(["listing"])),
        ("claimed", json!(["search"])),
    ] {
        lab.readings.borrow_mut()[field] = value;
        assert!(authorize().is_err(), "{field}");
        *lab.readings.borrow_mut() = original.clone();
    }
    assert_eq!(authorize()?["data"], a["decision"]);
    Ok(())
}

#[test]
fn a47_reordered_and_repeated_readings_resume_the_same_order_once() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, p) = lab.setup()?;
    worker.activate(&lab.sign(&p), &Value::Null)?;
    lab.readings.borrow_mut()["claimed"] = json!(["search", "other"]);
    let (key, a) = reserve(&worker, &p)?;
    drop(worker);

    {
        let mut readings = lab.readings.borrow_mut();
        readings["claimed"] = json!(["other", "search", "search"]);
        readings["ids"].as_array_mut().unwrap().reverse();
        let records = readings["records"].as_array_mut().unwrap();
        records.push(records[0].clone());
        records.reverse();
    }
    let merged = lab.open()?.tick()?;
    assert_eq!(merged["result"], "MERGED", "{merged}");
    assert_eq!(merged["key"], key);
    let worker = lab.open()?;
    assert_eq!(worker.tick()?["result"], "IDLE");
    assert_eq!(worker.tick()?["result"], "IDLE");
    let db = &worker.primary().ledger;
    let selection = db.last("intake", string(&p["scope"])?)?;
    let listing = array(&selection["candidates"])
        .iter()
        .find(|c| c["profile"] == "listing")
        .context("LISTING")?;
    assert_eq!(listing["impact"], 12);
    assert_eq!(listing["reason"], "PROCESSED");
    let outcomes = db.history("follow", &key)?;
    assert_eq!(array(&outcomes).len(), 1);
    assert_eq!(outcomes[0]["action"], "OBSERVED");
    assert_eq!(
        db.history("usage", &digest(&p))?,
        json!([
            {"count":1,"spent":0,"reserved":p["reserve"],"key":key},
            {"count":1,"spent":20,"reserved":0}
        ])
    );
    assert_eq!(
        lab.remote()?
            .requests(string(&a["decision"]["order"]["workId"])?)?,
        ["createRef", "createPR", "publishStatus", "merge"]
    );
    Ok(())
}

#[test]
fn a47_two_workers_resume_each_checkpoint_with_one_key_and_one_reservation() -> Result<()> {
    let lab = Lab::new()?;
    let (first, p) = lab.setup()?;
    first.activate(&lab.sign(&p), &Value::Null)?;
    let second = lab.open()?;
    let stale = second.intake(&p)?;
    let (key, a) = reserve(&first, &p)?;
    assert!(
        second
            .claim(&p, &stale, winner(array(&stale["candidates"])).unwrap())
            .is_err()
    );
    drop(first);
    for site in lab.sites.values() {
        site.now.set(site.now.get() + 1);
    }
    let f = second.primary();
    second.authorize(&p, f, &key, &a)?;
    drop(second);
    let third = lab.open()?;
    let f = third.primary();
    let order = &a["decision"]["order"];
    let admitted = f.admit_as(&order.to_string(), true)?["job"].clone();
    assert_eq!(admitted["phase"], "ADMITTED");
    let worker = lab.open()?;
    let result = worker.tick()?;
    assert_eq!(result["result"], "MERGED", "{result}");
    assert_eq!(result["key"], key);
    assert_eq!(
        worker.primary().ledger.last("usage", &digest(&p))?["count"],
        1
    );
    assert!(!f.ledger.current(&admitted)?);
    assert_eq!(
        lab.remote()?.requests(string(&order["workId"])?)?,
        ["createRef", "createPR", "publishStatus", "merge"]
    );
    Ok(())
}

#[test]
fn a48_last_reservation_covers_one_order_and_unknown_costs_are_not_refunded() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, mut p) = lab.setup()?;
    p["causeLimit"] = 1.into();
    p["maxOrders"] = 1.into();
    p["budget"] = p["reserve"].clone();
    worker.activate(&lab.sign(&p), &Value::Null)?;
    let (key, a) = reserve(&worker, &p)?;
    assert!(!worker.available(&p)?);
    let f = worker.primary();
    worker.authorize(&p, f, &key, &a)?;
    let admitted = f.admit_as(&a["decision"]["order"].to_string(), true)?["job"].clone();
    let attempt = f.build(&admitted, &json!([]), &json!({}))?;
    assert_eq!(attempt["cost"], 10);
    worker.cancel("COST_UNRESOLVED")?;
    lab.open()?.tick()?;
    assert_eq!(
        f.ledger.last("usage", &digest(&p))?,
        json!({"count":1,"spent":10,"reserved":0})
    );
    assert!(!worker.available(&p)?);
    let mut short = p.clone();
    short["budget"] = 29.into();
    short["version"] = 2.into();
    assert!(worker.activate(&lab.sign(&short), &Value::Null).is_err());
    Ok(())
}

#[test]
fn a46_a_late_owner_invalidates_even_an_already_signed_assignment() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, p) = lab.setup()?;
    worker.activate(&lab.sign(&p), &Value::Null)?;
    let (key, a) = reserve(&worker, &p)?;
    worker.authorize(&p, worker.primary(), &key, &a)?;
    drop(worker);
    lab.readings.borrow_mut()["claimed"] = json!(["listing"]);
    let worker = lab.open()?;
    let denied = worker.tick()?;
    assert_eq!(denied["reason"], "STALE_SELECTION");
    let f = worker.primary();
    assert!(!f.ledger.get("revoked", &key)?.is_null());
    assert_eq!(f.ledger.load(&key)?["phase"], "HELD");
    assert_eq!(f.ledger.last("usage", &digest(&p))?["reserved"], 0);
    lab.readings.borrow_mut()["claimed"] = json!([]);
    let (new_key, new_assignment) = reserve(&worker, &p)?;
    assert_ne!(new_key, key);
    worker.authorize(&p, f, &new_key, &new_assignment)?;
    assert_eq!(f.ledger.get("approval", &new_key)?["data"]["previous"], key);
    Ok(())
}

#[test]
fn a41_the_first_clock_sample_cannot_be_replaced_by_a_later_good_one() -> Result<()> {
    use crate::factory::Services;
    use std::cell::Cell;
    struct Clock(Cell<Option<u64>>, u64);
    impl Services for Clock {
        fn now(&self) -> u64 {
            self.0.take().unwrap_or(self.1)
        }
        fn authorize(&self, _: &str, _: &str) -> Result<bool> {
            Ok(false)
        }
        fn reserve(&self, _: &Value) -> Result<bool> {
            panic!("unexpected model attempt")
        }
        fn continuity(&self, _: &str, _: &str) -> Result<bool> {
            Ok(false)
        }
    }
    for delta in [0, 1, 90] {
        let lab = Lab::new()?;
        let (mut w, p) = lab.setup()?;
        w.activate(&lab.sign(&p), &Value::Null)?;
        let now = number(&p["issuedAt"]);
        let bad = match delta {
            0 => 0,
            1 => now - 1,
            _ => now + number(&p["maxDelay"]),
        };
        w.factories.get_mut("listing").unwrap().services =
            Rc::new(Clock(Cell::new(Some(bad)), now));
        assert_eq!(w.tick()?["result"], "HELD");
        assert_eq!(lab.open()?.tick()?["result"], "HELD");
        assert!(w.primary().ledger.last("usage", &digest(&p))?.is_null());
    }
    Ok(())
}
