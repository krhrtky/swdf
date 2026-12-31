use super::*;

struct Merged {
    lab: Rc<Lab>,
    permit: Value,
    key: String,
    job: Value,
    success: Value,
    deadline: u64,
}

impl Merged {
    fn new(configure: impl FnOnce(&Lab, &mut Value)) -> Result<Self> {
        let lab = Lab::new()?;
        let (worker, mut permit) = lab.setup()?;
        permit["profiles"]["listing"]["observation"]["within"] = 10.into();
        configure(&lab, &mut permit);
        worker.activate(&lab.sign(&permit), &Value::Null)?;
        let first = worker.tick()?;
        assert_eq!(first["result"], "MERGED", "{first}");
        assert_eq!(first["profile"], "listing");
        let key = string(&first["key"])?.to_owned();
        let f = worker.primary();
        let job = f.ledger.load(&key)?;
        let watch = f.ledger.last("watch", &f.auth().scope())?;
        assert_eq!(watch["key"], key);
        assert_eq!(watch["tracking"]["merge"], first["merge"]);
        assert!(f.ledger.last("follow", &key)?.is_null());
        let deadline = number(&watch["tracking"]["deadline"]);
        let success = lab.observe(&watch, &job)?.remove(0);
        assert_eq!(success["data"]["failures"], 0);
        Ok(Self {
            lab,
            permit,
            key,
            job,
            success,
            deadline,
        })
    }

    fn report(&self, fields: Value) -> Value {
        let mut body = self.success["data"].clone();
        body.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        seal(&self.lab.observer, &body)
    }

    fn unmet(&self) -> Value {
        self.report(json!({"id":"unmet","failures":1,"evidence":"navigation-errors"}))
    }

    fn tick(&self, now: u64, reports: Value) -> Result<Value> {
        for site in self.lab.sites.values() {
            site.now.set(now);
        }
        self.lab
            .reports
            .borrow_mut()
            .insert(self.key.clone(), reports);
        self.lab.open()?.tick()
    }

    fn check(&self, actions: &[&str], orders: u64) -> Result<Value> {
        let worker = self.lab.open()?;
        let f = worker.primary();
        assert_eq!(f.ledger.load(&self.key)?, self.job);
        let history = f.ledger.history("follow", &self.key)?;
        let actual: Vec<_> = array(&history).iter().map(|r| &r["action"]).collect();
        assert_eq!(json!(actual), json!(actions));
        let assessment = crate::readiness::outcome::assess(&f.auth(), &self.job, f.services.now())?;
        assert_eq!(assessment["stage"], "OUTCOME");
        assert_eq!(
            assessment["outcome"],
            actions.last().copied().unwrap_or("WAIT")
        );
        assert_eq!(assessment["observation"]["deadline"], self.deadline);
        let usage = f.ledger.last("usage", &digest(&self.permit))?;
        assert_eq!(usage["count"], orders);
        let writes: u64 =
            f.ledger
                .db
                .query_row("SELECT count(*) FROM local_requests", [], |r| r.get(0))?;
        assert_eq!(writes, orders * 4);
        let assignment = f.ledger.get("assignment", &self.key)?;
        Ok(f.auth().gov().get(&assignment["decision"])?["observations"].clone())
    }

    fn assert_suspended(&self) -> Result<()> {
        let worker = self.lab.open()?;
        let f = worker.primary();
        assert_eq!(f.auth().current()?["state"], "SUSPENDED");
        assert_eq!(
            f.ledger.get("cancelled", &digest(&self.permit))?["reason"],
            "R35"
        );
        assert!(!f.ledger.get("revoked", &self.key)?.is_null());
        Ok(())
    }
}

#[test]
fn a51_restart_waits_for_the_right_merge_and_counts_replays_once() -> Result<()> {
    let t = Merged::new(|_, _| {})?;
    let now = number(&t.permit["issuedAt"]);
    assert_eq!(t.tick(now + 1, json!([]))?["result"], "WAIT");
    let other = t.report(json!({"merge":t.job["order"]["base"]}));
    assert_eq!(t.tick(now + 2, json!([other]))?["result"], "WAIT");
    assert_eq!(t.check(&[], 1)?, json!([]));
    assert_eq!(
        t.lab
            .open()?
            .primary()
            .ledger
            .last("rejectedObservation", &t.key)?,
        other
    );
    let next = t.tick(now + 3, json!([t.success, t.success]))?;
    assert_eq!(next["result"], "MERGED", "{next}");
    assert_eq!(next["profile"], "search");
    assert_eq!(next["base"], t.job["merge"]);
    assert_ne!(next["key"], t.key);
    assert_eq!(t.tick(now + 4, json!([t.success]))?["result"], "IDLE");
    let records = t.check(&["OBSERVED"], 2)?;
    assert_eq!(array(&records).len(), 1);
    assert_eq!(records[0]["evaluated"], true);
    Ok(())
}

#[test]
fn a51_deadline_and_late_success_do_not_clear_an_unobserved_merge() -> Result<()> {
    for silent in [false, true] {
        let t = Merged::new(|_, _| {})?;
        let at_deadline = t.report(json!({"id":"deadline","at":t.deadline}));
        let reports = if silent {
            json!([])
        } else {
            json!([at_deadline])
        };
        assert_eq!(t.tick(t.deadline, reports)?["result"], "HELD");
        let late = t.report(json!({"id":"late","at":t.deadline+1}));
        assert_eq!(
            t.tick(t.deadline + 1, json!([t.success, late]))?["result"],
            "HELD"
        );
        let records = t.check(&["OVERDUE"], 1)?;
        assert_eq!(records[0]["type"], "DEADLINE");
        assert!(array(&records).iter().all(|r| r["evaluated"] == false));
        assert!(
            array(&records)
                .iter()
                .any(|r| r["timing"] == "LATE_RECEIPT")
        );
        assert!(array(&records).iter().any(|r| r["timing"] == "LATE"));
    }
    Ok(())
}

#[test]
fn a51_conflicting_timely_reports_suspend_in_both_orders() -> Result<()> {
    for success_first in [false, true] {
        let t = Merged::new(|_, _| {})?;
        let (reports, first) = if success_first {
            (json!([t.success, t.unmet()]), "OBSERVED")
        } else {
            (json!([t.unmet(), t.success]), "REEVALUATE")
        };
        let step = t.tick(t.deadline - 1, reports)?;
        assert_eq!(step["result"], "HELD", "{step}");
        t.assert_suspended()?;
        let records = t.check(&[first, "SUSPENDED"], 1)?;
        assert_eq!(array(&records).len(), 2);
        assert!(array(&records).iter().all(|r| r["timing"] == "ON_TIME"));
    }
    Ok(())
}

fn only_listing(lab: &Lab) {
    let mut readings = lab.readings.borrow_mut();
    readings["records"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["signal"] == "listing");
    readings["ids"] = array(&readings["records"])
        .iter()
        .map(|r| r["id"].clone())
        .collect();
}

#[test]
fn a52_unmet_outcome_proposes_one_alternative_for_the_same_cause() -> Result<()> {
    let t = Merged::new(|lab, p| {
        only_listing(lab);
        p["profiles"]["search"]["cause"] = p["profiles"]["listing"]["cause"].clone();
    })?;
    let report = t.unmet();
    let next = t.tick(t.deadline - 2, json!([report, report]))?;
    assert_eq!(next["result"], "MERGED", "{next}");
    assert_eq!(next["profile"], "search");
    assert_ne!(next["key"], t.key);
    assert_eq!(next["base"], t.job["merge"]);
    assert_eq!(t.tick(t.deadline - 1, json!([report]))?["result"], "IDLE");
    let worker = t.lab.open()?;
    let f = worker.primary();
    let first = f.ledger.get("assignment", &t.key)?;
    let second = f.ledger.get("assignment", string(&next["key"])?)?;
    assert_eq!(second["cause"], first["cause"]);
    assert_ne!(second["decision"]["id"], first["decision"]["id"]);
    let proposal = f.auth().gov().get(&second["decision"])?["proposal"].clone();
    let assessment = crate::readiness::outcome::assess(&f.auth(), &t.job, f.services.now())?;
    assert_eq!(assessment["nextAction"]["code"], "REFER");
    let parent = &proposal["parent"];
    assert_eq!(parent["key"], t.key);
    assert_eq!(parent["merge"], t.job["merge"]);
    assert_eq!(proposal["evidence"], json!([parent]));
    assert_eq!(
        f.ledger.history("unmet", string(&first["cause"])?)?,
        json!([parent])
    );
    assert_eq!(array(&t.check(&["REEVALUATE"], 2)?).len(), 1);
    Ok(())
}

#[test]
fn a52_repeated_unmet_outcome_cannot_rerun_the_same_hypothesis() -> Result<()> {
    let t = Merged::new(|lab, _| only_listing(lab))?;
    let report = t.unmet();
    for now in [t.deadline - 2, t.deadline - 1] {
        assert_eq!(t.tick(now, json!([report, report]))?["result"], "IDLE");
    }
    assert_eq!(array(&t.check(&["REEVALUATE"], 1)?).len(), 1);
    Ok(())
}

#[test]
fn a53_confirmed_miss_overrides_success_even_after_expiry_and_restart() -> Result<()> {
    let t = Merged::new(|_, _| {})?;
    t.lab.readings.borrow_mut()["claimed"] = json!(["search"]);
    assert_eq!(
        t.tick(t.deadline - 1, json!([t.success]))?["result"],
        "IDLE"
    );
    t.lab.readings.borrow_mut()["claimed"] = json!([]);
    let miss =
        t.report(json!({"id":"miss","missed":true,"at":null,"samples":null,"failures":null}));
    let mut forged = miss.clone();
    forged["signature"] = "invalid".into();
    assert_eq!(
        t.tick(t.deadline + 1, json!([forged, miss]))?["result"],
        "HELD"
    );
    t.assert_suspended()?;
    assert_eq!(
        t.tick(t.deadline + 2, json!([t.success, miss]))?["result"],
        "HELD"
    );
    t.assert_suspended()?;
    let records = t.check(&["OBSERVED", "SUSPENDED"], 1)?;
    assert_eq!(array(&records).len(), 2);
    assert_eq!(records[1]["observation"]["missed"], true);
    assert_eq!(records[1]["action"], "SUSPENDED");
    Ok(())
}

#[test]
fn a66_a_renamed_profile_cannot_repeat_an_unmet_hypothesis_or_publish_unsigned_results()
-> Result<()> {
    let t = Merged::new(|_, p| {
        p["profiles"]["search"]["cause"] = p["profiles"]["listing"]["cause"].clone();
        p["profiles"]["search"]["hypothesis"] = p["profiles"]["listing"]["hypothesis"].clone();
    })?;
    let worker = t.lab.open()?;
    let f = worker.primary();
    let fake = json!({"merge":t.job["merge"],"missed":false,"met":true,"at":t.job["confirmedAt"],"evidence":"unsigned"});
    assert!(f.follow_up(&t.key, &fake).is_err());
    assert!(
        f.auth()
            .gov()
            .observe(&t.job["order"], &fake, f.services.now())
            .is_err()
    );
    assert_eq!(t.check(&[], 1)?, json!([]));
    let event = t.tick(t.deadline - 2, json!([t.unmet()]))?;
    assert_eq!(event["result"], "IDLE", "{event}");
    assert_eq!(array(&t.check(&["REEVALUATE"], 1)?).len(), 1);
    let pending = crate::readiness::outcome::assess(&f.auth(), &t.job, f.services.now())?;
    assert_eq!(pending["nextAction"]["code"], "COMPARE");
    Ok(())
}
