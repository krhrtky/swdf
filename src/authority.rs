use crate::{
    call,
    candidate::validate_plan,
    digest,
    governance::{Governance, array, number, positive, text, time},
    integrity::{authenticate, measure, validate_keys},
    key_of,
    ledger::Ledger,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub struct Authority<'a> {
    pub ledger: &'a Ledger,
    pub config: &'a Value,
    pub keys: &'a Value,
    pub clock: &'a dyn Fn() -> u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Approval {
    Explicit,
    Delegated,
    Automatic,
}

fn rank(state: &str) -> u8 {
    match state {
        "SUSPENDED" => 3,
        "UNKNOWN" => 2,
        "DEGRADED" => 1,
        _ => 0,
    }
}

fn reference(value: &Value) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn state(decision: &Value) -> &'static str {
    match decision.as_str() {
        Some("SUSPENDED") => "SUSPENDED",
        Some("DEGRADED") => "DEGRADED",
        _ => "UNKNOWN",
    }
}

pub fn contradiction(order: &Value) -> Option<String> {
    let mut seen = HashMap::new();
    for c in array(&order["criteria"]) {
        let input = (c["given"].as_str()?.trim(), c["when"].as_str()?.trim());
        let expected = c["then"].as_str()?.trim();
        if seen
            .insert(input, expected)
            .is_some_and(|old| old != expected)
        {
            return c["id"].as_str().map(str::to_owned);
        }
    }
    None
}

pub fn shadow_review(shadow: &Value) -> Result<Value> {
    let mut observations = Vec::new();
    for sample in array(&shadow["samples"]) {
        let verdict = call("gate", std::slice::from_ref(&sample["snapshot"]))?;
        observations.push(json!({"id":sample["id"],"human":sample["human"],"evidence":sample["evidence"],"verdict":verdict}));
    }
    let mut result = call(
        "assessShadow",
        &[
            shadow["criteria"].clone(),
            shadow["plan"].clone(),
            json!(observations),
        ],
    )?;
    result["observations"] = observations.into();
    Ok(result)
}

fn shadow_fault(shadow: &Value, target: &Value) -> Result<Option<&'static str>> {
    if call("shadowMatches", &[shadow.clone(), target.clone()])? != true {
        return Ok(Some("UNKNOWN"));
    }
    let review = shadow_review(shadow)?;
    Ok(
        if number(&review["misses"]) > 0 || number(&review["violations"]) > 0 {
            Some("SUSPENDED")
        } else if number(&review["unknown"]) > 0 {
            Some("UNKNOWN")
        } else if number(&review["rejected"]) > 0 {
            Some("DEGRADED")
        } else if review["decision"] != "REVIEW" {
            Some("UNKNOWN")
        } else {
            None
        },
    )
}

fn valid_acceptance(report: &Value) -> bool {
    let acceptance = &report["acceptance"];
    acceptance.as_object().is_some_and(|m| m.len() == 38)
        && (1..=38).all(|i| reference(&acceptance[format!("A{i:02}")]))
        && [
            "gate",
            "model",
            "verifier",
            "replay",
            "isolation",
            "monitor",
            "permissions",
            "protection",
        ]
        .iter()
        .all(|&id| reference(&report["certification"][id]))
}

impl<'a> Authority<'a> {
    pub fn gov(&self) -> Governance<'a> {
        Governance { auth: *self }
    }

    pub fn initialize(&self) -> Result<()> {
        self.gov().initialize()
    }

    pub fn scope(&self) -> String {
        format!(
            "{}/{}",
            self.config["repo"],
            self.config["target"].as_str().unwrap_or_default()
        )
    }

    fn health_key(&self) -> String {
        if self.config.get("delegationProfile").is_some() {
            return format!("{}/{}", self.scope(), digest(self.config));
        }
        self.scope()
    }

    pub fn current(&self) -> Result<Value> {
        self.ledger.last("health", &self.health_key())
    }

    pub(crate) fn signed_approval(&self, order: &Value) -> Result<Value> {
        let entry = self.ledger.get("approval", &key_of(order))?;
        if entry.is_null() {
            return Ok(Value::Null);
        }
        if entry["data"]["type"] == "delegatedApproval" {
            return authenticate(self.keys, "authorizer", "delegatedApproval", &entry);
        }
        authenticate(self.keys, "maintainer", "approval", &entry)
    }

    pub fn approval(&self, order: &Value) -> Result<Value> {
        let data = self.signed_approval(order)?;
        if data["type"] == "delegatedApproval" {
            return crate::autonomy::verify_approval(
                self,
                &self.ledger.get("approval", &key_of(order))?,
                (self.clock)(),
            );
        }
        Ok(data)
    }

    pub fn begin(&self) -> Result<Value> {
        self.initialize()?;
        self.ledger.atomic(|| {
            let previous = self.current()?;
            ensure!(previous["state"] != "HEALTHY", "STILL_HEALTHY");
            if previous["state"] == "REQUALIFYING" {
                return Ok(previous["generation"].clone());
            }
            let generation = number(&previous["generation"])
                .checked_add(1)
                .context("GENERATION")?;
            ensure!(time(generation), "GENERATION");
            self.ledger.append(
                "health",
                &self.health_key(),
                &json!({"state":"REQUALIFYING","generation":generation,"at":(self.clock)()}),
            )?;
            Ok(generation.into())
        })
    }

    fn measured_certificate(&self, q: &Value, measured: &Value) -> Result<Value> {
        ensure!(q.is_object(), "GRANT");
        let mut q = q.clone();
        q["configDigest"] = measured["configDigest"].clone();
        let c = self.config;
        Ok(
            json!({"type":"grant","repo":c["repo"],"target":c["target"],"mode":c["mode"],"owner":c["owner"],"qualification":q}),
        )
    }

    pub fn certificate(&self, q: &Value) -> Result<Value> {
        self.measured_certificate(q, &measure(self.config, &Value::Null)?)
    }

    fn compare_config(&self, q: &Value, comparison: &Value, initial: bool) -> Result<Value> {
        let target = json!({
            "scope": self.scope(), "config": q["configDigest"],
            "generation": q["generation"], "issuer": self.config["assessor"]
        });
        let runs = if initial {
            comparison["runs"].clone()
        } else {
            json!([])
        };
        self.gov()
            .evaluate_config(&target, &comparison["baseline"], &runs)
    }

    fn check_release(
        &self,
        report: &Value,
        q: &Value,
        measured: &Value,
        assessment: &Value,
        now: u64,
    ) -> Result<Vec<Value>> {
        let c = self.config;
        let target = json!({
            "repo": c["repo"], "target": c["target"], "app": c["app"], "allow": c["allow"],
            "tests": c["tests"], "mutations": c["mutations"], "qualification": q,
            "profileDigest": digest(c), "inputs": measured["inputs"]
        });
        let mut faults = Vec::new();
        if assessment["decision"] != "REVIEW" {
            faults.push(json!({"rule":"R20","state":state(&assessment["decision"])}));
        }
        if let Some(status) = shadow_fault(&report["shadow"], &target)? {
            faults.push(json!({"rule":"R05","state":status}));
        }
        if !valid_acceptance(report) {
            faults.push(json!({"rule":"R13","state":"UNKNOWN"}));
        }
        let service = call("assessServices", &[report["services"].clone(), now.into()])?;
        if service != "PASS" {
            faults.push(json!({"rule":"R18","state":state(&service)}));
        }
        let coverage = &report["coverage"];
        if !self.gov().accepts_coverage(
            &self.scope(),
            coverage,
            assessment["receipt"].as_str().context("R20")?,
        )? || !c["mutations"].as_object().is_some_and(|m| {
            m.keys()
                .all(|id| array(&coverage["mandatory"]).contains(&json!(id)))
        }) {
            faults.push(json!({"rule":"R21","state":"UNKNOWN"}));
        }
        let agent = &report["agent"];
        if agent["plan"]["config"] != q["configDigest"]
            || call(
                "qualifyAgent",
                &[agent["plan"].clone(), agent["rounds"].clone()],
            )? != "REVIEW"
        {
            faults.push(json!({"rule":"R28","state":"UNKNOWN"}));
        }
        let expansion = self.gov().expansion(
            &self.scope(),
            q["changeClass"].as_str().context("R22")?,
            &c["allow"],
            now,
        )?;
        if expansion["decision"] != "REVIEW" {
            faults.push(json!({"rule":"R22","state":"UNKNOWN","holds":expansion["holds"]}));
        }
        faults.sort_by_key(|f| std::cmp::Reverse(rank(state(&f["state"]))));
        Ok(faults)
    }

    pub fn grant(&self, envelope: &Value, heartbeat: &Value) -> Result<()> {
        validate_keys(self.keys)?;
        let granted=self.ledger.atomic(||{
            let mut data=authenticate(self.keys,"maintainer","grant",envelope)?;
            let report=data.as_object_mut().context("GRANT")?.remove("report").context("GRANT")?;
            let q=&data["qualification"];
            let measured=measure(self.config,&Value::Null)?;
            let now=(self.clock)();
            let pending=self.current()?;
            ensure!(pending["state"]=="REQUALIFYING" && pending["generation"]==q["generation"]
                && call("validSchedule",std::slice::from_ref(q))? == true && time(now)
                && number(&q["issuedAt"])<=now && now<number(&q["expiresAt"])
                && text(&data["owner"]) && matches!(data["mode"].as_str(),Some("local"|"qualification"|"shadow"|"auto"))
                && data==self.measured_certificate(q,&measured)? && reference(&report["evidence"]), "GRANT");
            if data["mode"]=="qualification" {
                ensure!(self.config["testRepository"]==true && report["dedicatedRepo"]==data["repo"]
                    && report["testOnly"]==true,"TEST_ONLY");
            }
            if data["mode"]=="auto" {
                let assessment=self.compare_config(q,&report["comparison"],true)?;
                let faults=self.check_release(&report,q,&measured,&assessment,now)?;
                if let Some(first)=faults.first() {
                    let failure = json!({
                        "envelope": envelope, "faults": faults, "assessment": assessment["receipt"]
                    });
                    self.ledger.append("failedGrant", &self.scope(), &failure)?;
                    self.stop(state(&first["state"]),"REQUALIFYING",&assessment["receipt"])?;
                    // The failed assessment and stop must commit before the caller sees the rejection.
                    return Ok(false);
                }
            }
            let initial=self.check_monitor(heartbeat,q,now)?;
            ensure!(initial["run"].is_null() && initial["fault"].is_null(),"INITIAL_MONITOR");
            let grant=digest(envelope);
            let monitor=digest(heartbeat);
            let record=json!({"generation":q["generation"],"state":"HEALTHY","at":now,"grant":grant,
                "monitorAt":initial["at"],"monitor":monitor,"runs":[],"completed":[]});
            ensure!(call("qualified",&[data.clone(),q.clone(),self.snapshot(&record,q,now)])? == true,"NOT_CURRENT");
            self.ledger.put("grant",&grant,envelope)?;
            self.ledger.put("monitor",&monitor,heartbeat)?;
            self.ledger.append("health",&self.health_key(),&record)?;
            Ok(true)
        })?;
        ensure!(granted, "REQUALIFYING");
        Ok(())
    }

    fn check_monitor(&self, envelope: &Value, q: &Value, now: u64) -> Result<Value> {
        let data = authenticate(self.keys, "monitor", "monitor", envelope)?;
        ensure!(
            data["scope"] == self.scope()
                && data["generation"] == q["generation"]
                && data["configDigest"] == q["configDigest"]
                && positive(&data["at"])
                && number(&data["at"]) <= now
                && number(&data["at"]) >= number(&q["issuedAt"])
                && reference(&data["evidence"]),
            "MONITOR"
        );
        Ok(data)
    }

    fn snapshot(&self, h: &Value, q: &Value, now: u64) -> Value {
        json!({"repo":self.config["repo"],"target":self.config["target"],"changeClass":q["changeClass"],
            "configDigest":q["configDigest"],"generation":h["generation"],"state":h["state"],
            "trustedClock":time(now) && now>=number(&h["at"]),"now":now,"monitorAt":h["monitorAt"],
            "evidenceAuthenticated":true,"runs":h["runs"]})
    }

    fn release_fault(
        &self,
        data: &Value,
        now: u64,
        grant: &Value,
    ) -> Result<Option<(&'static str, &'static str, Value)>> {
        let q = &data["qualification"];
        let report = &data["report"];
        let assessment = self.compare_config(q, &report["comparison"], false)?;
        let expansion = self.gov().expansion(
            &self.scope(),
            q["changeClass"].as_str().context("R22")?,
            &self.config["allow"],
            now,
        )?;
        let service = call("assessServices", &[report["services"].clone(), now.into()])?;
        let decision = &assessment["decision"];
        Ok(if decision == "SUSPENDED" {
            Some(("SUSPENDED", "R30", assessment["receipt"].clone()))
        } else if service != "PASS" {
            Some((state(&service), "R18", grant.clone()))
        } else if decision == "UNKNOWN" {
            Some(("UNKNOWN", "R30", assessment["receipt"].clone()))
        } else if expansion["decision"] != "REVIEW" {
            Some(("UNKNOWN", "R22", expansion["holds"].clone()))
        } else if decision != "REVIEW" {
            Some((state(decision), "R30", assessment["receipt"].clone()))
        } else {
            None
        })
    }

    fn read_health(&self, h: &Value, now: u64, persist: bool) -> Result<Value> {
        let envelope = self
            .ledger
            .get("grant", h["grant"].as_str().context("GRANT")?)?;
        let data = authenticate(self.keys, "maintainer", "grant", &envelope)?;
        let q = &data["qualification"];
        ensure!(
            digest(&envelope) == h["grant"]
                && ["mode", "repo", "target", "owner"]
                    .iter()
                    .all(|&k| data[k] == self.config[k]),
            "SCOPE"
        );
        if data["mode"] == "auto" {
            if let Some((status, rule, source)) = self.release_fault(&data, now, &h["grant"])? {
                if persist {
                    self.stop(status, rule, &source)?;
                }
                return Ok(Value::Null);
            }
        }
        let monitor = self
            .ledger
            .get("monitor", h["monitor"].as_str().context("MONITOR")?)?;
        let heartbeat = self.check_monitor(&monitor, q, now)?;
        let mut runs = Vec::new();
        for completed in h["completed"].as_array().context("MONITOR")? {
            let signed = self
                .ledger
                .get("monitor", completed["ref"].as_str().context("MONITOR")?)?;
            let mut event = self.check_monitor(&signed, q, number(&completed["at"]))?;
            ensure!(
                digest(&signed) == completed["ref"] && event["run"].is_object(),
                "MONITOR"
            );
            event["run"]["completedAt"] = completed["at"].clone();
            event["run"]["authenticated"] = true.into();
            runs.push(event["run"].take());
        }
        let snapshot = self.snapshot(h, q, now);
        ensure!(
            digest(&monitor) == h["monitor"]
                && heartbeat["at"] == h["monitorAt"]
                && h["runs"] == json!(runs),
            "MONITOR"
        );
        if call(
            "qualified",
            &[self.config.clone(), q.clone(), snapshot.clone()],
        )? != true
        {
            ensure!(!persist, "LAPSE");
            return Ok(Value::Null);
        }
        if persist && now > number(&h["at"]) {
            let mut updated = h.clone();
            updated["at"] = now.into();
            self.ledger.append("health", &self.health_key(), &updated)?;
        }
        Ok(
            json!({"snapshot":snapshot,"q":q,"ref":digest(h),"criteria":data["report"]["shadow"]["criteria"]}),
        )
    }

    pub(crate) fn health_snapshot(&self) -> Result<Value> {
        if !self.ledger.db.is_readonly("main")? {
            let vault = self.config["runtime"]["vault"]
                .as_str()
                .context("DEPLOYMENT")?;
            let ledger = Ledger::read_only(std::path::Path::new(vault))?;
            return ledger.snapshot(|| {
                Authority {
                    ledger: &ledger,
                    ..*self
                }
                .health_snapshot()
            });
        }
        let h = self.current()?;
        if h["state"] != "HEALTHY" {
            return Ok(Value::Null);
        }
        self.read_health(&h, (self.clock)(), false)
    }

    pub fn health(&self) -> Result<Value> {
        self.ledger.atomic(|| {
            let h = self.current()?;
            if h["state"] != "HEALTHY" {
                return Ok(Value::Null);
            }
            match self.read_health(&h, (self.clock)(), true) {
                Ok(live) => Ok(live),
                Err(_) => {
                    self.stop("UNKNOWN", "R15_R16", &Value::Null)?;
                    Ok(Value::Null)
                }
            }
        })
    }

    pub fn report(&self, envelope: &Value) -> Result<Value> {
        self.ledger.atomic(|| {
            let current = self.current()?;
            let Some(reference) = current["grant"].as_str() else {
                return Ok(false.into());
            };
            let grant = self.ledger.get("grant", reference)?;
            let grant = authenticate(self.keys, "maintainer", "grant", &grant)?;
            let mut data = self.check_monitor(envelope, &grant["qualification"], (self.clock)())?;
            let id = digest(envelope);
            if !self.ledger.get("monitor", &id)?.is_null() {
                return Ok((!self.health()?.is_null()).into());
            }
            self.ledger.put("monitor", &id, envelope)?;
            if !data["fault"].is_null() {
                self.stop(
                    data["fault"].as_str().context("STOP_REASON")?,
                    "MONITOR",
                    &json!(id),
                )?;
                return Ok(false.into());
            }
            let live = self.health()?;
            if live.is_null() {
                return Ok(false.into());
            }
            let mut h = self.current()?;
            let now = &live["snapshot"]["now"];
            let fresh = number(&data["at"]) >= number(&h["monitorAt"]);
            // A newer heartbeat cannot invalidate evidence of an earlier scheduled failure.
            ensure!(fresh || data["run"]["verdict"] == "FAIL", "OUT_OF_ORDER");
            if !data["run"].is_null() {
                if !data["run"].is_object() {
                    self.stop("UNKNOWN", "MONITOR", &json!(id))?;
                    return Ok(false.into());
                }
                data["run"]["completedAt"] = now.clone();
                data["run"]["authenticated"] = true.into();
                h["runs"]
                    .as_array_mut()
                    .context("MONITOR")?
                    .push(data["run"].take());
                h["completed"]
                    .as_array_mut()
                    .context("MONITOR")?
                    .push(json!({"ref":id,"at":now}));
            }
            h["at"] = now.clone();
            if fresh {
                h["monitorAt"] = data["at"].clone();
                h["monitor"] = id.into();
            }
            self.ledger.append("health", &self.health_key(), &h)?;
            Ok((!self.health()?.is_null()).into())
        })
    }

    pub fn stop(&self, status: &str, reason: &str, source: &Value) -> Result<()> {
        ensure!(rank(status) > 0, "STOP_REASON");
        self.ledger.atomic(|| {
            let mut h = self.current()?;
            if h.is_null() {
                h = json!({"generation":0});
            }
            let event = json!({"state":status,"reason":reason,"at":(self.clock)(),"source":source});
            self.ledger.append("fault", &self.scope(), &event)?;
            if rank(h["state"].as_str().unwrap_or_default()) <= rank(status) {
                h.as_object_mut()
                    .context("STATE")?
                    .extend(event.as_object().context("STATE")?.clone());
            }
            self.ledger.append("health", &self.health_key(), &h)?;
            let mut stmt = self
                .ledger
                .db
                .prepare("SELECT id FROM records WHERE kind='approval'")?;
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for id in ids {
                let entry = self.ledger.get("approval", &id)?;
                let order = &entry["data"]["order"];
                if order["repo"] == self.config["repo"] && order["target"] == self.config["target"]
                {
                    self.revoke(order, reason)?;
                }
            }
            Ok(())
        })
    }

    pub fn revoke(&self, order: &Value, reason: &str) -> Result<()> {
        self.ledger.atomic(|| {
            let id = key_of(order);
            if self.ledger.get("approval", &id)?.is_null()
                || !self.ledger.get("revoked", &id)?.is_null()
            {
                return Ok(());
            }
            let epoch = self.advance_epoch()?;
            self.ledger.put(
                "revoked",
                &id,
                &json!({"epoch":epoch,"reason":reason,"at":(self.clock)()}),
            )
        })
    }

    fn next_epoch(&self) -> Result<u64> {
        let epoch = self.ledger.last("epoch", &self.scope())?;
        let next = number(&epoch["epoch"]).checked_add(1).context("EPOCH")?;
        ensure!(time(next), "EPOCH");
        Ok(next)
    }

    fn advance_epoch(&self) -> Result<u64> {
        let epoch = self.next_epoch()?;
        self.ledger
            .append("epoch", &self.scope(), &json!({"epoch":epoch}))?;
        Ok(epoch)
    }

    pub fn draft(&self, order: &Value, expires_at: u64, previous: &Value) -> Result<Value> {
        self.draft_with_health(order, expires_at, previous, &self.health()?)
    }

    pub(crate) fn draft_with_health(
        &self,
        order: &Value,
        expires_at: u64,
        previous: &Value,
        live: &Value,
    ) -> Result<Value> {
        let c = self.config;
        let material = self.gov().material(order)?;
        let runtime = &c["runtime"];
        ensure!(
            !live.is_null()
                && !material.is_null()
                && order["repo"] == c["repo"]
                && order["repo"] != c["factoryRepo"]
                && order["target"] == c["target"]
                && contradiction(order).is_none()
                && (c["mode"] != "auto"
                    || call(
                        "sameCriteria",
                        &[live["criteria"].clone(), order["criteria"].clone()]
                    )? == true)
                && time(expires_at)
                && number(&live["snapshot"]["now"]) < expires_at
                && positive(&runtime["cap"])
                && positive(&runtime["budget"])
                && text(&runtime["model"])
                && text(&runtime["vault"])
                && text(&material["proposal"]["source"]),
            "APPROVAL"
        );
        let measured = measure(c, &material)?;
        ensure!(
            live["q"]["configDigest"] == measured["configDigest"],
            "CONFIG"
        );
        let mut epoch = self.next_epoch()?;
        if let Some(id) = previous.as_str() {
            if !self.ledger.get("approval", id)?.is_null()
                && self.ledger.get("revoked", id)?.is_null()
            {
                epoch += 1;
            }
        }
        let mut plan = json!({"orderDigest":digest(order),"profileDigest":digest(c),"allow":c["allow"],"app":c["app"],
            "tests":c["tests"],"mutations":c["mutations"],"inputs":measured["inputs"],"epoch":epoch,"qualification":live["q"]});
        plan["policyDigest"] = call("policyDigest", std::slice::from_ref(&plan))?;
        validate_plan(order, &plan, &c["profile"])?;
        Ok(
            json!({"type":"approval","order":order,"plan":plan,"mode":c["mode"],"owner":c["owner"],
            "expiresAt":expires_at,"lists":measured["lists"],"revision":measured["revision"],"previous":previous,
            "ticket":material["proposal"]["source"]}),
        )
    }

    pub(crate) fn previous(&self, order: &Value) -> Result<Value> {
        let material = self.gov().material(order)?;
        let source = material["proposal"]["source"]
            .as_str()
            .context("MATERIAL")?;
        let ticket = format!("{}/{}", order["repo"], source);
        let old = self.ledger.last("ticket", &ticket)?;
        if let Some(previous) = old["id"].as_str() {
            let job = self.ledger.load(previous)?;
            ensure!(
                job["phase"] == "HELD"
                    && job["pending"].is_null()
                    && (job["pr"].is_null() || !self.ledger.get("closed", previous)?.is_null()),
                "PREVIOUS_WORK"
            );
        }
        Ok(old["id"].clone())
    }

    pub(crate) fn target_version(&self, order: &Value) -> Result<Value> {
        let target = self.ledger.last("targetEvidence", &self.scope())?;
        ensure!(
            target["base"] == order["base"] && positive(&target["version"]),
            "BASE_MISMATCH"
        );
        Ok(target["version"].clone())
    }

    pub(crate) fn automatic_plan(&self, order: &Value, until: u64, live: &Value) -> Result<Value> {
        let material = self.gov().material(order)?;
        ensure!(
            number(&self.config["runtime"]["cap"]) <= number(&self.config["runtime"]["budget"]),
            "BUDGET"
        );
        ensure!(!self.gov().superseded(order)?, "SUPERSEDED");
        let end = until
            .min(number(&live["q"]["expiresAt"]))
            .min(number(&material["proposal"]["observation"]["deadline"]));
        let mut data = self.draft_with_health(order, end, &self.previous(order)?, live)?;
        data["start"] = json!("onApproval");
        Ok(data)
    }

    pub fn approve(&self, envelope: &Value) -> Result<Value> {
        let data = authenticate(self.keys, "maintainer", "approval", envelope)?;
        ensure!(data.get("start").is_none(), "START");
        self.store_approval(envelope, &data, Approval::Explicit)
    }

    pub(crate) fn approve_delegated(&self, envelope: &Value) -> Result<Value> {
        let data = crate::autonomy::verify_approval(self, envelope, (self.clock)())?;
        self.store_approval(envelope, &data, Approval::Delegated)
    }

    pub(crate) fn register_individual(&self, envelope: &Value) -> Result<Value> {
        let data = authenticate(self.keys, "maintainer", "approval", envelope)?;
        ensure!(data["start"] == "onApproval", "START");
        self.store_approval(envelope, &data, Approval::Automatic)
    }

    fn store_approval(&self, envelope: &Value, data: &Value, mode: Approval) -> Result<Value> {
        let plan = self.ledger.atomic(|| {
            let order = &data["order"];
            let id = key_of(order);
            let live = self.health()?;
            if live.is_null() {
                // Expiry revokes prior approvals even though this new approval is rejected.
                return Ok(Value::Null);
            }
            let automatic = mode == Approval::Automatic;
            if mode != Approval::Delegated {
                ensure!(self.ledger.get("assignment", &id)?.is_null(), "RESERVED");
            }
            if automatic {
                let request = self.ledger.last("individualRequest", &id)?;
                if request["state"] == "APPROVED" {
                    let ready = self.ledger.get("individualReady", &id)?;
                    ensure!(
                        self.ledger.get("approval", &id)? == *envelope
                            && ready["approval"] == digest(data)
                            && ready["orderDigest"] == digest(order)
                            && self.ledger.get("revoked", &id)?.is_null(),
                        "APPROVAL"
                    );
                    return Ok(data["plan"].clone());
                }
                ensure!(
                    request["state"] == "PENDING"
                        && request["targetVersion"] == self.target_version(order)?
                        && request["data"] == *data
                        && request["reference"] == digest(data),
                    "STALE_REQUEST"
                );
            }
            let expires = number(&data["expiresAt"]);
            let expected = if automatic {
                self.automatic_plan(order, expires, &live)?
            } else {
                let draft = self.draft_with_health(order, expires, &data["previous"], &live)?;
                if mode == Approval::Delegated {
                    crate::autonomy::bind_approval(self, draft)?
                } else {
                    draft
                }
            };
            ensure!(
                self.ledger.get("approval", &id)?.is_null()
                    && self.ledger.load(&id)?.is_null()
                    && *data == expected,
                "APPROVAL"
            );
            let ticket = format!(
                "{}/{}",
                order["repo"],
                data["ticket"].as_str().context("TICKET")?
            );
            let previous = self.previous(order)?;
            ensure!(previous == data["previous"], "TICKET");
            if let Some(old) = previous.as_str() {
                self.revoke(&self.ledger.load(old)?["order"], "SUPERSEDED")?;
            }
            let plan = &data["plan"];
            ensure!(plan["epoch"] == self.advance_epoch()?, "EPOCH");
            let profile = plan["profileDigest"].as_str().context("PROFILE")?;
            if self.ledger.get("profile", profile)?.is_null() {
                self.ledger.put("profile", profile, self.config)?;
            }
            self.ledger.put("approval", &id, envelope)?;
            self.ledger.append("ticket", &ticket, &json!({"id":id}))?;
            if automatic {
                let reference = digest(data);
                self.ledger.put(
                    "individualReady",
                    &id,
                    &json!({"approval":reference,"orderDigest":digest(order),"targetVersion":self.target_version(order)?}),
                )?;
                self.ledger.append(
                    "individualQueue",
                    &self.scope(),
                    &json!({"key":id,"approval":reference}),
                )?;
                self.ledger.append(
                    "individualRequest",
                    &id,
                    &json!({"state":"APPROVED","reference":reference}),
                )?;
            }
            Ok(plan.clone())
        })?;
        ensure!(!plan.is_null(), "APPROVAL");
        Ok(plan)
    }
}
