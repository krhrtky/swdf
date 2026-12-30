use super::super::permit::acceptance;
use super::*;

fn activity(worker: &Worker) -> Result<(u64, u64, u64)> {
    Ok(worker.primary().ledger.db.query_row(
        "SELECT (SELECT count(*) FROM records WHERE kind='approval'),
                (SELECT count(*) FROM jobs), (SELECT count(*) FROM local_requests)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?)
}

struct OtherSource(Rc<Lab>);

impl Environment for OtherSource {
    fn snapshot(&self, p: &Value) -> Result<Value> {
        let mut data = self.0.snapshot(p)?["data"].take();
        data["source"] = "unregistered".into();
        Ok(seal(&self.0.source, &data))
    }

    fn authorize(&self, _: &Value, _: &Value, _: &Value) -> Result<Value> {
        panic!("unregistered source reached authorization")
    }

    fn observe(&self, w: &Value, job: &Value) -> Result<Vec<Value>> {
        self.0.observe(w, job)
    }

    fn stopped(&self, job: &Value) -> Result<bool> {
        self.0.stopped(job)
    }
}

#[test]
fn a40_invalid_delegations_and_out_of_scope_sources_never_start_work() -> Result<()> {
    let lab = Lab::new()?;
    let (mut worker, p) = lab.setup()?;
    let site = &lab.sites["listing"];
    assert_eq!(worker.tick().unwrap_err().to_string(), "AUTHENTICATION");
    let reject = |signed: Value, reason: &str| -> Result<()> {
        let err = worker.activate(&signed, &Value::Null).unwrap_err();
        assert_eq!(err.to_string(), reason);
        assert!(worker.permit().is_err());
        assert_eq!(activity(&worker)?, (0, 0, 0));
        Ok(())
    };
    reject(seal(&lab.authorizer, &p), "AUTHENTICATION")?;
    let mut tests = site.config.clone();
    tests["tests"]["static"].as_array_mut().unwrap().pop();
    let mut profile = site.config.clone();
    profile["profile"]["limits"]["idle"] = 1.into();
    for (pointer, value, reason) in [
        ("/expiresAt", json!(site.now.get()), "DELEGATION"),
        ("/scope", json!("102/main"), "DELEGATION"),
        ("/scope", json!("101/other"), "DELEGATION"),
        ("/sourceKey", site.keys["observer"].clone(), "DELEGATION"),
        ("/profiles/listing/goalId", json!("unknown"), "PROFILE"),
        (
            "/profiles/listing/files",
            json!(["src/search.ts"]),
            "PROFILE",
        ),
        (
            "/profiles/listing/criteria/0/then",
            json!("true を返す"),
            "PROFILE",
        ),
        ("/profiles/listing/config", json!(digest(&tests)), "PROFILE"),
        (
            "/profiles/listing/config",
            json!(digest(&profile)),
            "PROFILE",
        ),
        (
            "/profiles/listing/qualification/generation",
            json!(99),
            "PROFILE",
        ),
    ] {
        let mut changed = p.clone();
        let field = changed.pointer_mut(pointer).unwrap();
        assert_ne!(*field, value, "{pointer}");
        *field = value;
        reject(lab.sign(&changed), reason)?;
    }
    worker.env = Rc::new(OtherSource(lab.clone()));
    worker.activate(&lab.sign(&p), &Value::Null)?;
    let result = worker.tick()?;
    assert_eq!(result["result"], "HELD");
    assert_eq!(result["reason"], "SOURCE");
    assert_eq!(activity(&worker)?, (0, 0, 0));
    let f = worker.primary();
    let individual = f.client().submit("demo", &site.order.to_string())?;
    let held = f.ledger.audit(string(&individual["auditRef"])?)?;
    assert_eq!(held["phase"], "HELD");
    assert_eq!(held["reason"], "UNAPPROVED");
    assert_eq!(held["attempt"], 0);
    assert_eq!(activity(&worker)?, (0, 1, 0));
    Ok(())
}

#[test]
fn a54_monitor_signature_binds_all_sixteen_results_and_read_only_shadow_to_the_target() -> Result<()>
{
    let lab = Lab::new()?;
    let (worker, mut p) = lab.setup()?;
    p["mode"] = "auto".into();
    let site = &lab.sites["listing"];
    let mut report = json!({"type":"autonomyAcceptance", "scope":p["scope"], "delegation":digest(&p),
        "profiles":digest(&p["profiles"]), "version":p["version"], "cases":{},
        "shadow":{"matched":true,"writes":0,"cases":3,"evidence":digest(&json!("shadow"))}});
    for id in 39..=54 {
        report["cases"][format!("A{id}")] = json!({"result":"PASS",
            "observer":"independent","evidence":digest(&json!(["acceptance",id]))});
    }
    let valid = seal(&site.monitor, &report);
    let verify = |policy: &Value, envelope: &Value| acceptance(&site.keys, policy, envelope);
    verify(&p, &valid)?;
    assert_eq!(
        verify(&p, &lab.sign(&report)).unwrap_err().to_string(),
        "AUTHENTICATION"
    );
    for id in 39..=54 {
        let mut missing = report.clone();
        missing["cases"]
            .as_object_mut()
            .unwrap()
            .remove(&format!("A{id}"));
        assert!(verify(&p, &seal(&site.monitor, &missing)).is_err(), "A{id}");
    }
    for (pointer, value) in [
        ("/shadow/writes", json!(1)),
        ("/shadow/matched", json!(false)),
        ("/shadow/cases", json!(0)),
        ("/cases/A54/result", json!("FAIL")),
        ("/cases/A39/observer", json!("")),
        (
            "/cases/A40/evidence",
            report["cases"]["A39"]["evidence"].clone(),
        ),
    ] {
        let mut changed = report.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert_eq!(
            verify(&p, &seal(&site.monitor, &changed))
                .unwrap_err()
                .to_string(),
            "ACCEPTANCE",
            "{pointer}"
        );
    }
    for (pointer, value) in [
        ("/version", json!(2)),
        ("/scope", json!("102/main")),
        ("/source", json!("other-metrics")),
        ("/goals/navigation/target", json!("別の観測条件")),
        ("/profiles/search/config", json!(digest(&json!("changed")))),
    ] {
        let mut changed = p.clone();
        *changed.pointer_mut(pointer).unwrap() = value;
        assert!(verify(&changed, &valid).is_err(), "{pointer}");
    }
    assert_eq!(activity(&worker)?, (0, 0, 0));
    Ok(())
}

#[test]
fn a54_emergency_stop_survives_restart_and_preserves_observation_and_audit() -> Result<()> {
    let lab = Lab::new()?;
    let (worker, p) = lab.setup()?;
    let signed = lab.sign(&p);
    worker.activate(&signed, &Value::Null)?;
    let first = worker.tick()?;
    assert_eq!(first["result"], "MERGED", "{first}");
    let key = string(&first["key"])?;
    let job = worker.primary().ledger.load(key)?;
    assert_eq!(job["approvalSource"], "delegation");
    let intake = worker
        .primary()
        .ledger
        .last("intake", string(&p["scope"])?)?;
    let other = array(&intake["candidates"])
        .iter()
        .find(|c| c["profile"] == "search" && c["reason"] == "PROPOSE")
        .context("SEARCH")?;
    let unselected = key_of(&other["order"]);
    assert!(worker.primary().ledger.last("follow", key)?.is_null());
    assert_eq!(activity(&worker)?, (1, 1, 4));
    worker.emergency_stop("operator")?;
    drop(worker);
    for site in lab.sites.values() {
        site.now.set(number(&first["next"]));
    }
    let reopened = lab.open()?;
    assert_eq!(
        reopened
            .activate(&signed, &Value::Null)
            .unwrap_err()
            .to_string(),
        "CANCELLED"
    );
    for _ in 0..2 {
        let cycle = reopened.tick()?;
        assert_eq!(cycle["result"], "HELD");
        assert_eq!(cycle["reason"], "INACTIVE");
        assert_eq!(activity(&reopened)?, (1, 1, 4));
        for site in lab.sites.values() {
            site.now.set(number(&cycle["next"]));
        }
    }
    let f = reopened.primary();
    assert!(f.ledger.get("approval", &unselected)?.is_null());
    assert!(f.ledger.load(&unselected)?.is_null());
    let history = f.ledger.history("follow", key)?;
    assert_eq!(array(&history).len(), 1);
    assert_eq!(history[0]["action"], "OBSERVED");
    assert_eq!(history[0]["merge"], job["merge"]);
    let independent = crate::ledger::Ledger::read_only(lab.sites["listing"].vault())?;
    let audit = independent.audit(string(&job["auditRef"])?)?;
    assert_eq!(audit["id"], key);
    assert_eq!(audit["phase"], "MERGED");
    assert_eq!(audit["merge"], job["merge"]);
    assert_eq!(
        f.ledger.get("cancelled", &digest(&p))?["reason"],
        "operator"
    );
    assert!(f.ledger.active(string(&p["scope"])?)?.is_null());
    Ok(())
}
