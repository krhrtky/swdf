use crate::{
    canonical_json, digest,
    factory::Factory,
    governance::{Governance, array, key, number, time},
    integrity::authenticate,
    key_of, order,
    readiness::{Code, Finding, Stage, assess, inspect},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

fn identity(p: &Value) -> Value {
    json!({"id":p["id"],"version":p["version"]})
}

pub(crate) fn adoption(record: &Value, draft: &Value, mut issues: Vec<Finding>) -> Value {
    if draft["order"].is_null() {
        issues.push(Finding::new(Code::OrderRequired));
    }
    let recommendation = match record["decision"]["decision"].as_str() {
        Some("DECLINE") => Some(Code::Decline),
        Some("DEFER") => Some(Code::Defer),
        _ => match record["recommendation"].as_str() {
            Some("DECLINE") => Some(Code::Decline),
            Some("DEFER") => Some(Code::Defer),
            Some("PROPOSE") => None,
            _ => Some(Code::Escalate),
        },
    };
    if let Some(reason) = recommendation {
        issues.push(Finding::new(reason).at("proposal"));
    }
    if !array(&record["invalidations"]).is_empty() {
        issues.push(Finding::new(Code::Revoked).at("proposal"));
    }
    let mut assessment = assess(Stage::Adoption, false, issues);
    assessment["proposal"] = identity(&record["proposal"]);
    assessment["orderDigest"] = draft["orderDigest"].clone();
    assessment["draftRef"] = draft["reference"].clone();
    assessment
}

impl Governance<'_> {
    pub fn review_proposal(&self, id: &str, version: u64, raw: Option<&str>) -> Result<Value> {
        self.bind_draft(id, version, raw, None)
    }

    pub fn revise_proposal(
        &self,
        id: &str,
        version: u64,
        previous: &str,
        raw: &str,
    ) -> Result<Value> {
        self.bind_draft(id, version, Some(raw), Some(previous))
    }

    fn bind_draft(
        &self,
        id: &str,
        version: u64,
        raw: Option<&str>,
        previous: Option<&str>,
    ) -> Result<Value> {
        let proposal = json!({"id":id,"version":version});
        let (order, hash) = match raw {
            Some(text) => {
                let Some(order) = order::parse(text) else {
                    return Ok(assess(
                        Stage::Adoption,
                        false,
                        vec![Finding::new(Code::InvalidOrder)],
                    ));
                };
                let hash = digest(&order);
                (order, Value::String(hash))
            }
            None => (Value::Null, Value::Null),
        };
        let db = self.auth.ledger;
        let k = key(&proposal);
        db.atomic(|| {
            let record = self.get(&proposal)?;
            ensure!(!record.is_null(), "PROPOSAL");
            let old = db.last("orderDraft", &k)?;
            let scope = self.auth.scope();
            if !old.is_null() {
                ensure!(old["scope"] == scope, "SCOPE");
                if old["orderDigest"] == hash {
                    return db.last("readiness", &k);
                }
            }
            ensure!(record["decision"].is_null(), "DECIDED");
            ensure!(
                old["reference"].as_str() == previous
                    || (previous.is_none() && old["order"].is_null() && raw.is_some()),
                "STALE_DRAFT"
            );
            let reference = digest(&json!([proposal, scope, hash, old["reference"]]));
            let draft = json!({"proposal":proposal,"scope":scope,"order":order,"orderDigest":hash,
                "previous":old["reference"],"reference":reference});
            db.append("orderDraft", &k, &draft)?;
            if old.is_null() {
                db.append("individualProposal", &scope, &json!({"proposal":proposal}))?;
            }
            let issues = if order.is_null() {
                vec![]
            } else {
                vec![Finding::new(Code::EvidenceUnavailable).at("base")]
            };
            let decision = adoption(&record, &draft, issues);
            db.append("readiness", &k, &decision)?;
            Ok(decision)
        })
    }

    pub fn proposal_readiness(&self, id: &str, version: u64) -> Result<Value> {
        let k = key(&json!({"id":id,"version":version}));
        self.auth.ledger.last("readiness", &k)
    }
}

impl Factory {
    pub fn refresh_target(&self, order: &Value) -> Result<Value> {
        ensure!(self.ledger.db.is_autocommit(), "OPEN_TRANSACTION");
        ensure!(
            order["repo"] == self.config["repo"]
                && order["target"] == self.config["target"]
                && order["repo"] != self.config["factoryRepo"]
                && order::parse(&canonical_json(order)).is_some(),
            "SCOPE"
        );
        let scope = self.auth().scope();
        let before = self.ledger.last("targetEvidence", &scope)?;
        let base = self.github.target_head(order);
        let at = self.services.now();
        let evidence = self.ledger.atomic(|| {
            let last=self.ledger.last("targetEvidence",&scope)?;
            let seen=base.as_ref().ok();
            ensure!(before == last || seen.map(String::as_str)==last["base"].as_str(),"STALE_READ");
            let known=seen.map_or_else(||last["known"].clone(), |head|json!(head));
            let version=number(&last["version"])+u64::from(known!=last["known"]);
            let evidence=json!({"base":seen, "known":known, "version":version, "at":at, "configDigest":digest(&self.config)});
            if last != evidence {
                self.ledger.append("targetEvidence", &scope, &evidence)?;
            }
            Ok(evidence)
        })?;
        base?;
        ensure!(time(at), "CLOCK");
        Ok(evidence)
    }

    pub fn review_proposal(&self, id: &str, version: u64, raw: Option<&str>) -> Result<Value> {
        let result = self.auth().gov().review_proposal(id, version, raw)?;
        if result["draftRef"].is_null() || raw.is_none() {
            return Ok(result);
        }
        self.review_draft(&result["proposal"])
    }

    fn review_draft(&self, proposal: &Value) -> Result<Value> {
        let k = key(proposal);
        let draft = self.ledger.last("orderDraft", &k)?;
        let record = self.auth().gov().get(proposal)?;
        let order = &draft["order"];
        if !record["decision"].is_null() || order.is_null() {
            return self.ledger.last("readiness", &k);
        }
        let facts = self.refresh_target(order).unwrap_or_default();
        let mut findings = inspect(&self.candidate, &self.config, order, facts["base"].as_str());
        let id = key_of(order);
        if !self.ledger.load(&id)?.is_null() || !self.auth().gov().decision_for(&id)?.is_null() {
            findings.push(Finding::new(Code::KeyConflict));
        }
        let decision = adoption(&record, &draft, findings);
        self.record_readiness(&draft, decision)
    }

    fn record_readiness(&self, draft: &Value, mut decision: Value) -> Result<Value> {
        let k = key(&draft["proposal"]);
        decision["proposal"] = draft["proposal"].clone();
        decision["orderDigest"] = draft["orderDigest"].clone();
        decision["draftRef"] = draft["reference"].clone();
        self.ledger.atomic(|| {
            ensure!(self.ledger.last("orderDraft", &k)? == *draft, "STALE_DRAFT");
            if self.ledger.last("readiness", &k)? != decision {
                self.ledger.append("readiness", &k, &decision)?;
            }
            Ok(decision)
        })
    }
}

impl Factory {
    fn individual_draft(&self, order: &Value) -> Result<Value> {
        let decision = self.auth().gov().decision_for(&key_of(order))?;
        let draft = self.ledger.last("orderDraft", &key(&decision))?;
        ensure!(
            decision["decision"] == "ACCEPT"
                && decision["order"] == *order
                && decision.get("delegation").is_none()
                && draft["scope"] == self.auth().scope()
                && draft["order"] == *order
                && draft["orderDigest"] == digest(order),
            "DRAFT"
        );
        Ok(draft)
    }

    pub fn approval_request(&self, id: &str) -> Result<Value> {
        let request = self.ledger.last("individualRequest", id)?;
        if request["state"] != "PENDING" || !self.ledger.get("approval", id)?.is_null() {
            return Ok(Value::Null);
        }
        let data = &request["data"];
        let live = self.auth().health_snapshot()?;
        if live.is_null()
            || request["reference"] != digest(data)
            || self.auth().target_version(&data["order"]).ok().as_ref()
                != Some(&request["targetVersion"])
            || self
                .auth()
                .automatic_plan(&data["order"], number(&data["expiresAt"]), &live)
                .as_ref()
                .ok()
                != Some(data)
        {
            return Ok(Value::Null);
        }
        Ok(data.clone())
    }

    pub fn reject_approval(&self, id: &str, reference: &str) -> Result<()> {
        self.ledger.atomic(|| {
            let request = self.ledger.last("individualRequest", id)?;
            ensure!(
                request["state"] == "PENDING"
                    && request["reference"] == reference
                    && self.ledger.get("approval", id)?.is_null(),
                "STALE_REQUEST"
            );
            self.ledger.append(
                "individualRequest",
                id,
                &json!({"state":"REJECTED","reference":reference}),
            )
        })
    }

    pub fn prepare_approval(&self, order: &Value, expires_at: u64) -> Result<Value> {
        let draft = self.individual_draft(order)?;
        let id = key_of(order);
        let auth = self.auth();
        let request = self.ledger.last("individualRequest", &id)?;
        if !self.ledger.get("approval", &id)?.is_null()
            || !self.ledger.load(&id)?.is_null()
            || matches!(
                request["state"].as_str(),
                Some("REJECTED" | "EXPIRED" | "BASE_MISMATCH")
            )
        {
            return self.record_readiness(&draft, self.client().read_assessment(&id, None));
        }
        let evidence = self.refresh_target(order).unwrap_or_default();
        let mut issues = inspect(
            &self.candidate,
            &self.config,
            order,
            evidence["base"].as_str(),
        );
        let live = auth.health()?;
        let until = request["data"]["expiresAt"]
            .as_u64()
            .map_or(expires_at, |bound| bound.min(expires_at));
        let pending = request["state"] == "PENDING";
        let expired = until <= self.services.now();
        if expired {
            issues.push(Finding::new(Code::Expired).at("expiresAt"));
        }
        if live.is_null() {
            issues.push(Finding::new(Code::Qualification));
        } else if auth.gov().material(order)?.is_null() || auth.gov().superseded(order)? {
            issues.push(Finding::new(Code::Revoked));
        } else if auth.previous(order).is_err() {
            issues.push(Finding::new(Code::Held).at("previous"));
        }
        let plan = auth.automatic_plan(order, until, &live).ok();
        if issues.is_empty() && plan.is_none() {
            issues.push(Finding::new(Code::PlanMismatch).at("plan"));
        }
        if issues.is_empty() && self.github.admit(order).is_err() {
            issues.push(Finding::new(Code::EvidenceUnavailable).at("remote"));
        }
        if pending
            && !evidence["version"].is_null()
            && evidence["version"] != request["targetVersion"]
            && !issues.iter().any(|f| f.code == Code::BaseMismatch)
        {
            issues.push(Finding::new(Code::BaseMismatch).at("base"));
        }
        let moved = issues.iter().any(|f| f.code == Code::BaseMismatch);
        if pending && (expired || moved || plan.as_ref() != Some(&request["data"])) {
            self.ledger.atomic(|| {
                ensure!(
                    self.ledger.last("individualRequest", &id)? == request,
                    "STALE_REQUEST"
                );
                self.ledger.append(
                    "individualRequest",
                    &id,
                    &json!({"state":if expired {"EXPIRED"} else if moved {"BASE_MISMATCH"} else {"STALE"},
                    "reference":request["reference"],"data":request["data"]}),
                )
            })?;
        } else if pending && issues.is_empty() {
            return self.record_readiness(
                &draft,
                assess(
                    Stage::Approval,
                    false,
                    vec![Finding::new(Code::SignaturePending)],
                ),
            );
        }
        if !issues.is_empty() {
            return self.record_readiness(&draft, assess(Stage::Approval, false, issues));
        }
        let data = plan.context("APPROVAL")?;
        let reproduced = match self.candidate.reproduce(order) {
            Ok(result) => result,
            Err(error) => {
                let code = match error.to_string().as_str() {
                    "NOT_REPRODUCED" => Code::NotReproduced,
                    "REGRESSION" => Code::Regression,
                    _ => Code::EvidenceUnavailable,
                };
                let check = json!({"code":code,"orderDigest":digest(order)});
                if self.ledger.last("individualCheck", &id)? != check {
                    self.ledger.append("individualCheck", &id, &check)?;
                }
                return self.record_readiness(
                    &draft,
                    assess(
                        Stage::Approval,
                        false,
                        vec![Finding::new(code).at("reproduction")],
                    ),
                );
            }
        };
        if self.github.admit(order).is_err() {
            return self.record_readiness(
                &draft,
                assess(
                    Stage::Approval,
                    false,
                    vec![Finding::new(Code::EvidenceUnavailable).at("remote")],
                ),
            );
        }
        let saved = self.ledger.atomic(|| {
            let live = auth.health()?;
            if live.is_null() {
                return Ok(false);
            }
            ensure!(
                self.ledger.load(&id)?.is_null()
                    && self.ledger.get("approval", &id)?.is_null()
                    && self.ledger.get("assignment", &id)?.is_null()
                    && self.individual_draft(order)? == draft
                    && auth.target_version(order)? == evidence["version"]
                    && auth.automatic_plan(order, until, &live)? == data,
                "STALE_PLAN"
            );
            let reference = digest(&data);
            let latest = self.ledger.last("individualRequest", &id)?;
            if latest["state"] == "PENDING" && latest["reference"] == reference {
                return Ok(true);
            }
            ensure!(
                latest.is_null() || latest["state"] == "STALE",
                "STALE_REQUEST"
            );
            let ready = assess(Stage::Approval, false, vec![]);
            ensure!(ready["canRequestApproval"] == true, "APPROVAL");
            self.record_readiness(&draft, ready)?;
            if self.ledger.get("individualRequest", &reference)?.is_null() {
                self.ledger.put("individualRequest", &reference, &data)?;
            }
            self.ledger.append(
                "individualRequest",
                &id,
                &json!({"state":"PENDING","reference":reference,"data":data,
                "targetVersion":evidence["version"],"reproduction":digest(&reproduced)}),
            )?;
            Ok(true)
        })?;
        let code = if saved {
            Code::SignaturePending
        } else {
            Code::Qualification
        };
        self.record_readiness(
            &draft,
            assess(Stage::Approval, false, vec![Finding::new(code)]),
        )
    }

    pub fn approve_and_queue(&self, envelope: &Value) -> Result<Value> {
        ensure!(self.ledger.db.is_autocommit(), "OPEN_TRANSACTION");
        let data = authenticate(&self.keys, "maintainer", "approval", envelope)?;
        let order = &data["order"];
        let id = key_of(order);
        ensure!(data["start"] == "onApproval", "START");
        let draft = self.individual_draft(order)?;
        let ready = self.ledger.get("individualReady", &id)?;
        if !ready.is_null() {
            ensure!(
                self.ledger.get("approval", &id)? == *envelope
                    && ready["approval"] == digest(&data)
                    && ready["orderDigest"] == digest(order),
                "APPROVAL"
            );
            return Ok(self.client().read_assessment(&id, None));
        }
        let request = self.ledger.last("individualRequest", &id)?;
        ensure!(
            request["state"] == "PENDING" && request["data"] == data,
            "STALE_REQUEST"
        );
        let head = self.refresh_target(order)?;
        if head["base"] != order["base"] || head["version"] != request["targetVersion"] {
            self.ledger.atomic(|| {
                if self.ledger.last("individualRequest", &id)? == request {
                    self.ledger.append(
                        "individualRequest",
                        &id,
                        &json!({"state":"BASE_MISMATCH","reference":request["reference"]}),
                    )?;
                }
                Ok(())
            })?;
            anyhow::bail!("BASE_MISMATCH");
        }
        self.github.admit(order)?;
        self.auth().register_individual(envelope)?;
        self.record_readiness(&draft, self.client().read_assessment(&id, None))
    }
}

impl Factory {
    fn recover_individual(&self, stopped: &impl Fn(&Value) -> bool) -> Result<()> {
        let job = self.ledger.active(&self.auth().scope())?;
        let Some(id) = job["id"].as_str() else {
            return Ok(());
        };
        if job["approvalSource"] == "delegation" {
            return Ok(());
        }
        if !job["pending"].is_null() {
            let observed = self.observe(&job, false)?;
            if !observed.is_null() && observed["pending"].is_null() {
                self.drive(&observed)?;
            }
        } else if !self.ledger.get("individualReady", id)?.is_null() && stopped(&job) {
            self.resume(id, number(&job["version"]), number(&job["owner"]), |_| true)?;
        }
        Ok(())
    }

    pub fn poll_individual(
        &self,
        interval: u64,
        expires_at: u64,
        stopped: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        ensure!(self.ledger.db.is_autocommit(), "OPEN_TRANSACTION");
        let now = self.services.now();
        ensure!(time(interval) && time(expires_at), "TIME");
        if !time(now) {
            self.auth().stop("UNKNOWN", "R15_R16", &Value::Null)?;
            self.recover_individual(&|_| false)?;
            anyhow::bail!("CLOCK");
        }
        let scope = self.auth().scope();
        let mut next = now
            .checked_add(interval)
            .filter(|n| time(*n))
            .context("TIME")?;
        let live = self.auth().health()?;
        let mut schedule = |at: u64| {
            if at > now {
                next = next.min(at);
            }
        };
        schedule(number(&live["q"]["expiresAt"]));
        schedule(number(&live["snapshot"]["monitorAt"]) + number(&live["q"]["maxGap"]));
        for run in array(&live["q"]["schedule"]) {
            schedule(number(&run["deadline"]));
        }
        self.recover_individual(&stopped)?;
        for entry in array(&self.ledger.individual_queue(&scope)?) {
            let id = entry["key"].as_str().context("QUEUE")?;
            let approval = self.ledger.get("approval", id)?;
            let data = &approval["data"];
            let order = &data["order"];
            ensure!(
                key_of(order) == id && entry["approval"] == digest(data),
                "QUEUE"
            );
            schedule(number(&data["expiresAt"]));
            let admitted = self.commit_admission(self.read_queued(order)?)?;
            if !admitted["job"].is_null() {
                self.drive(&admitted["job"])?;
            }
        }
        let mut results = Vec::new();
        for entry in array(&self.ledger.history("individualProposal", &scope)?) {
            let p = &entry["proposal"];
            let draft = self.ledger.last("orderDraft", &key(p))?;
            let record = self.auth().gov().get(p)?;
            let order = &draft["order"];
            let decision = if record["decision"]["decision"] == "ACCEPT" {
                let id = key_of(order);
                if let Some(deadline) = self.supervise_outcome(&id, self.services.now())? {
                    schedule(deadline);
                }
                let job = self.ledger.load(&id)?;
                schedule(number(&job["nextPoll"]));
                if !job.is_null() || !self.ledger.get("approval", &id)?.is_null() {
                    if job.is_null() {
                        let _ = self.refresh_target(order);
                    }
                    self.record_readiness(&draft, self.client().read_assessment(&id, None))?
                } else {
                    let decision = self.prepare_approval(order, expires_at)?;
                    let pending = self.ledger.last("individualRequest", &id)?;
                    schedule(number(&pending["data"]["expiresAt"]));
                    decision
                }
            } else if record["decision"].is_null() {
                self.review_draft(p)?
            } else {
                self.record_readiness(&draft, adoption(&record, &draft, vec![]))?
            };
            results.push(decision);
        }
        let active = self.ledger.active(&scope)?;
        schedule(number(&active["deadline"]));
        schedule(number(&active["nextPoll"]));
        let next = self.ledger.atomic(|| {
            let previous = number(&self.ledger.last("individualWake", &scope)?["next"]);
            let at = if previous > now {
                previous.min(next)
            } else {
                next
            };
            if at != previous {
                self.ledger
                    .append("individualWake", &scope, &json!({"next":at}))?;
            }
            Ok(at)
        })?;
        Ok(json!({"next":next,"assessments":results}))
    }
}
