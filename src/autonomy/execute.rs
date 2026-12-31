use super::intake::winner;
use super::*;

impl Worker {
    pub(super) fn available(&self, p: &Value) -> Result<bool> {
        let usage = self.primary().ledger.last("usage", &digest(p))?;
        Ok(number(&usage["count"]) < number(&p["maxOrders"])
            && number(&usage["spent"])
                .checked_add(number(&p["reserve"]))
                .is_some_and(|n| n <= number(&p["budget"])))
    }

    pub(super) fn claim(&self, p: &Value, s: &Value, c: &Value) -> Result<Option<String>> {
        let scope = string(&p["scope"])?;
        ensure!(
            winner(array(&s["candidates"])) == Some(c)
                && s["selected"] == c["id"]
                && s["delegation"] == digest(p),
            "SELECTION"
        );
        let order = &c["order"];
        let key = key_of(order);
        let name = string(&c["profile"])?;
        let f = self.factory(name)?;
        let profile = &p["profiles"][name];
        let permit = digest(p);
        let now = f.services.now();
        let exp = &c["experiment"];
        let until = number(&p["expiresAt"])
            .min(number(&profile["qualification"]["expiresAt"]))
            .min(number(&s["until"]).saturating_add(number(&p["freshness"])))
            .min(number(&exp["proposal"]["observation"]["deadline"]));
        ensure!(
            now < until
                && now >= number(&s["until"])
                && now - number(&s["until"]) < number(&p["freshness"]),
            "EXPIRED"
        );
        let decision = json!({"type":"adoption","id":c["id"],"version":c["version"],"order":order,
            "at":now,"decision":"ACCEPT","owner":p["authorizer"],"reason":profile["hypothesis"],
            "expiresAt":until,"delegation":permit,"delegationVersion":p["version"],
            "selectionRef":digest(s),"orderDigest":digest(order)});
        let assignment = json!({"decision":decision,"selection":s,"profile":name,"goal":c["goal"],
            "observation":profile["observation"],"cause":c["cause"],"reserved":p["reserve"]});
        let db = &f.ledger;
        db.atomic(|| {
            let at = f.services.now();
            current(&f.auth(), &decision["delegation"], at)?;
            ensure!(now <= at && at < until, "EXPIRED");
            ensure!(db.last("intake", scope)? == *s, "STALE_SELECTION");
            if db.individual_waiting(scope)? || !db.active(scope)?.is_null() {
                return Ok(None);
            }
            ensure!(
                f.auth().health_snapshot()?["q"] == profile["qualification"],
                "QUALIFICATION"
            );
            ensure!(
                db.last("slot", scope)?["key"].is_null()
                    && db.get("approval", &key)?.is_null()
                    && db.load(&key)?.is_null()
                    && self.available(p)?,
                "OVERLAP"
            );
            let cause = string(&c["cause"])?;
            let count = number(&db.last("cause", cause)?);
            ensure!(count < number(&p["causeLimit"]), "CAUSE_LIMIT");
            let gov = f.auth().gov();
            let proposal = &exp["proposal"];
            ensure!(
                gov.plan_experiment(proposal, &exp["plan"])? == digest(&exp["plan"])
                    && gov.submit_delegated(proposal)? != "CONFLICT"
                    && gov.get(proposal)?["recommendation"] == "PROPOSE",
                "R25"
            );
            let usage = db.last("usage", &permit)?;
            db.append(
                "usage",
                &permit,
                &json!({"count":number(&usage["count"])+1,"spent":number(&usage["spent"]),
                "reserved":p["reserve"],"key":key}),
            )?;
            db.append("cause", cause, &json!(count + 1))?;
            db.put("assignment", &key, &assignment)?;
            db.append("slot", scope, &json!({"key":key,"profile":name,"at":now}))?;
            Ok(Some(key))
        })
    }

    pub(super) fn select(&self, p: &Value) -> Result<Value> {
        let f = self.primary();
        let scope = string(&p["scope"])?;
        let active = f.ledger.active(scope)?;
        if !active.is_null() {
            return Ok(
                json!({"result":if active["pending"].is_null(){"WAIT"}else{"RECONCILE"},"key":active["id"]}),
            );
        }
        if f.ledger.individual_waiting(scope)? {
            return Ok(json!({"result":"WAIT","reason":"BUSY"}));
        }
        if !self.available(p)? {
            return Ok(json!({"result":"HELD","reason":"LIMIT"}));
        }
        let s = self.intake(p)?;
        f.ledger.atomic(|| self.save_intake(p, &s))?;
        let Some(c) = winner(array(&s["candidates"])) else {
            return Ok(json!({"result":"IDLE","selectionRef":digest(&s)}));
        };
        let Some(key) = self.claim(p, &s, c)? else {
            return Ok(json!({"result":"WAIT","reason":"BUSY","selectionRef":digest(&s)}));
        };
        let mut result = self.progress(p, &key)?;
        result["selectionRef"] = digest(&s).into();
        Ok(result)
    }

    pub(super) fn authorize(&self, p: &Value, f: &Factory, key: &str, a: &Value) -> Result<()> {
        let d = &a["decision"];
        let db = &f.ledger;
        if !db.get("approval", key)?.is_null() {
            return Ok(());
        }
        let gov = f.auth().gov();
        let selection = &a["selection"];
        let candidate = winner(array(&selection["candidates"])).context("SELECTION")?;
        ensure!(
            candidate["id"] == d["id"]
                && candidate["order"] == d["order"]
                && selection["selected"] == candidate["id"]
                && digest(selection) == d["selectionRef"],
            "SELECTION"
        );
        self.recheck(p, selection)?;
        if gov.get(d)?["decision"].is_null() {
            let signature = self.env.authorize(p, selection, d)?;
            ensure!(signature["data"] == *d, "DENIED");
            db.atomic(|| {
                current(&f.auth(), &d["delegation"], f.services.now())?;
                ensure!(gov.delegated(&signature)? == "REFER_TO_R01", "ADOPTION");
                Ok(())
            })?;
        }
        let mut request = db.get("signatureRequest", key)?;
        if request.is_null() {
            let ticket = format!("{}/{}", d["order"]["repo"], string(&d["id"])?);
            let prior = db.last("ticket", &ticket)?;
            let draft = f
                .auth()
                .draft(&d["order"], number(&d["expiresAt"]), &prior["id"])?;
            request = bind_approval(&f.auth(), draft)?;
            db.put("signatureRequest", key, &request)?;
        }
        let signature = self.env.authorize(p, selection, &request)?;
        ensure!(signature["data"] == request, "DENIED");
        db.atomic(|| {
            let usage = db.last("usage", &digest(p))?;
            ensure!(
                usage["key"] == key && usage["reserved"] == p["reserve"],
                "RESERVATION"
            );
            f.auth().approve_delegated(&signature)?;
            db.put("ready", key, &d["selectionRef"])
        })
    }

    pub(super) fn finish(&self, key: &str, reason: &str) -> Result<()> {
        let f = self.primary();
        let db = &f.ledger;
        let scope = f.auth().scope();
        db.atomic(|| {
            ensure!(db.last("slot", &scope)?["key"] == key, "SLOT");
            let a = db.get("assignment", key)?;
            let d = &a["decision"];
            let job = db.load(key)?;
            let success = matches!(reason, "OBSERVED" | "REEVALUATE");
            ensure!(
                job["pending"].is_null()
                    && (success && job["phase"] == "MERGED"
                        || !success
                            && (job.is_null()
                                || job["phase"] == "HELD"
                                    && (job["pr"].is_null() || !db.get("closed", key)?.is_null()))),
                "NOT_TERMINAL"
            );
            if !success {
                f.auth().revoke(&d["order"], reason)?;
                if job.is_null() && !db.get("approval",key)?.is_null() {
                    db.save(&Value::Null,json!({"id":key,"order":d["order"],"orderDigest":d["orderDigest"],
                        "approvalSource":"delegation","owner":1,"attempt":0,"cost":0,"phase":"HELD","reason":reason}),
                        "REFUSED",f.services.now(),json!({"rule":"R34"}))?;
                }
            }
            let permit = string(&d["delegation"])?;
            let usage = db.last("usage", permit)?;
            ensure!(
                usage["key"] == key && number(&job["cost"]) <= number(&usage["reserved"]),
                "RESERVATION"
            );
            db.append(
                "usage",
                permit,
                &json!({"spent":number(&usage["spent"])+number(&job["cost"]),
                "count":usage["count"],"reserved":0}),
            )?;
            db.append(
                "candidate",
                string(&d["id"])?,
                &json!({"version":d["version"],"key":key,"reason":reason,
                "retry":reason=="STALE_SELECTION"}),
            )?;
            db.append(
                "slot",
                &scope,
                &json!({"released":key,"reason":reason,"at":f.services.now()}),
            )
        })
    }

    pub(super) fn progress(&self, p: &Value, key: &str) -> Result<Value> {
        let a = self.primary().ledger.get("assignment", key)?;
        let f = self.factory(string(&a["profile"])?)?;
        let d = &a["decision"];
        let job = f.ledger.load(key)?;
        if !job["pending"].is_null() {
            f.observe(&job, false)?;
            return Ok(json!({"result":"RECONCILE","key":key}));
        }
        if job["phase"] == "MERGED" {
            return Ok(json!({"result":"WAIT","key":key}));
        }
        if job["phase"] == "INCIDENT" {
            self.cancel("INCIDENT")?;
            return Ok(json!({"result":"INCIDENT","key":key}));
        }
        if job["phase"] == "HELD" {
            if self.env.stopped(&job)?
                && (job["pr"].is_null() || !f.ledger.get("closed", key)?.is_null())
            {
                self.finish(key, "HELD")?;
            }
            return Ok(json!({"result":"HELD","key":key,"reason":job["reason"]}));
        }
        let now = f.services.now();
        if current(&f.auth(), &d["delegation"], now).is_err() || now >= number(&d["expiresAt"]) {
            if job.is_null() {
                self.finish(key, "CANCELLED")?;
            } else if self.env.stopped(&job)? {
                f.hold(&job, "CANCELLED", "R36", json!({}))?;
                if job["pr"].is_null() {
                    self.finish(key, "CANCELLED")?;
                }
            }
            return Ok(json!({"result":"HELD","reason":"CANCELLED","key":key}));
        }
        if job.is_null() {
            let confirmed = self
                .authorize(p, f, key, &a)
                .and_then(|()| self.recheck(p, &a["selection"]));
            if let Err(e) = confirmed {
                if matches!(
                    e.to_string().as_str(),
                    "STALE_SELECTION" | "DENIED" | "AUTHENTICATION" | "ADOPTION" | "APPROVAL"
                ) {
                    self.finish(key, &e.to_string())?;
                }
                return Err(e);
            }
            ensure!(f.ledger.get("ready", key)? == d["selectionRef"], "APPROVAL");
            let admitted = f.admit_as(&d["order"].to_string(), true)?;
            if !admitted["job"].is_null() {
                f.drive(&admitted["job"])?;
            }
        } else if number(&job["ciWait"]["nextPoll"]) <= f.services.now() {
            let stopped = self.env.stopped(&job)?;
            f.resume(key, number(&job["version"]), number(&job["owner"]), |_| {
                stopped
            })?;
        }
        let after = f.ledger.load(key)?;
        Ok(
            json!({"result":after["phase"],"reason":after["reason"],"key":key,"profile":a["profile"],
            "base":d["order"]["base"],"merge":after["merge"],"pr":after["pr"],"attempt":after["attempt"]}),
        )
    }
}
