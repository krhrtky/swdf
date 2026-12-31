use super::*;

impl Worker {
    fn record_result(&self, w: &Value, envelope: &Value) -> Result<()> {
        let key = string(&w["key"])?;
        let f = self.factory(string(&w["profile"])?)?;
        let db = &self.primary().ledger;
        let auth = Authority {
            ledger: db,
            ..f.auth()
        };
        let r = authenticate(&f.keys, "observer", "outcome", envelope)?;
        let Some(row) = product::classify(w, &r)? else {
            return db.append("rejectedObservation", key, envelope);
        };
        let id = digest(&json!([key, r["id"]]));
        let prior = db.get("outcome", &id)?;
        if prior == *envelope {
            return Ok(());
        }
        let now = f.services.now();
        let old = db.last("follow", key)?;
        let mut action = product::outcome(w, &row, !prior.is_null(), now);
        if prior.is_null() {
            db.put("outcome", &id, envelope)?;
        } else {
            db.append("conflictingObservation", key, envelope)?;
        }
        let job = db.load(key)?;
        let result = auth.gov().observe_delegated(&job["order"], &row, now)?;
        if action == "UNVERIFIED" || old["action"] == action {
            return Ok(());
        }
        if !old.is_null() || result["action"] != action {
            action = "SUSPENDED";
        }
        let event = json!({"action":action,"key":key,"merge":row["merge"],"profile":w["profile"],"at":now,"evidence":id});
        db.append("follow", key, &event)?;
        if action == "SUSPENDED" {
            auth.stop("SUSPENDED", "R35", &event)?;
            return self.cancel("R35");
        }
        let assignment = db.get("assignment", key)?;
        if action == "REEVALUATE" {
            db.append("unmet", string(&assignment["cause"])?, &event)?;
        }
        self.finish(key, action)?;
        let p = self.permit()?;
        if current(&auth, &json!(digest(&p)), now).is_err() {
            return self.disarm(&p, "SCHEDULE");
        }
        if now < number(&db.last("wake", &auth.scope())?["next"]) {
            self.schedule(&p, now, now)?;
        }
        Ok(())
    }

    pub(super) fn observe(&self) -> Result<()> {
        let f = self.primary();
        let mut incomplete = false;
        for w in array(&f.ledger.history("watch", &f.auth().scope())?) {
            let key = string(&w["key"])?;
            let job = f.ledger.load(key)?;
            product::check_merge(w, &job)?;
            match self.env.observe(w, &job) {
                Ok(reports) => {
                    for report in reports {
                        if authenticate(&f.keys, "observer", "outcome", &report).is_err() {
                            f.ledger.append(
                                "rejectedObservation",
                                key,
                                &json!({"digest":digest(&report),"reason":"AUTHENTICATION"}),
                            )?;
                            incomplete = true;
                            continue;
                        }
                        f.ledger.atomic(|| self.record_result(w, &report))?;
                    }
                }
                Err(_) => incomplete = true,
            }
            let now = f.services.now();
            if f.ledger.last("follow", key)?.is_null() && now >= number(&w["tracking"]["deadline"])
            {
                f.ledger.atomic(|| {
                    let a = f.ledger.get("assignment", key)?;
                    f.auth().gov().expire(&a["decision"], now)?;
                    f.ledger
                        .append("follow", key, &json!({"action":"OVERDUE","at":now}))?;
                    self.disarm(&self.permit()?, "OVERDUE")
                })?;
            }
        }
        ensure!(!incomplete, "OBSERVATION_INCOMPLETE");
        Ok(())
    }
}
