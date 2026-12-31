use super::intake::winner;
use super::*;

impl Worker {
    pub(super) fn available(&self, p: &Value) -> Result<bool> {
        delegation::available(&self.primary().ledger, p)
    }

    pub(super) fn claim(&self, p: &Value, s: &Value, c: &Value) -> Result<Option<String>> {
        let name = string(&c["profile"])?;
        let f = self.factory(name)?;
        let profile = &p["profiles"][name];
        let exp = &c["experiment"];
        let until = number(&profile["qualification"]["expiresAt"])
            .min(number(&s["until"]).saturating_add(number(&p["freshness"])))
            .min(number(&exp["proposal"]["observation"]["deadline"]));
        delegation::claim(
            &f.ledger,
            p,
            s,
            c,
            until,
            || Ok(f.services.now()),
            |decision, at| {
                current(&f.auth(), &decision["delegation"], at)?;
                ensure!(
                    f.auth().health_snapshot()?["q"] == profile["qualification"],
                    "QUALIFICATION"
                );
                let gov = f.auth().gov();
                let proposal = &exp["proposal"];
                ensure!(
                    gov.plan_experiment(proposal, &exp["plan"])? == digest(&exp["plan"])
                        && gov.submit_delegated(proposal)? != "CONFLICT"
                        && gov.get(proposal)?["recommendation"] == "PROPOSE",
                    "R25"
                );
                Ok(())
            },
        )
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
        product::dispatch(
            &s,
            || f.ledger.atomic(|| self.save_intake(p, &s)),
            |c, _, ()| {
                let Some(key) = self.claim(p, &s, c)? else {
                    return Ok(json!({"result":"WAIT","reason":"BUSY"}));
                };
                self.progress(p, &key)
            },
        )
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
        delegation::finish(
            &f.ledger,
            &f.auth().scope(),
            key,
            reason,
            f.services.now(),
            |order| f.auth().revoke(order, reason),
        )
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
            delegation::start(
                &f.ledger,
                p,
                key,
                |order| Ok(f.admit_as(&order.to_string(), true)?["job"].clone()),
                |job| f.drive(job).map(|_| ()),
            )?;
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
