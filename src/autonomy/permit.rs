use super::*;
use crate::integrity::{measure, validate_keys};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::collections::HashSet;

fn verify_roles(keys: &Value) -> Result<()> {
    validate_keys(keys)?;
    let mut seen = HashSet::new();
    for role in [
        "maintainer",
        "verifier",
        "monitor",
        "authorizer",
        "observer",
        "source",
    ] {
        let key = STANDARD.decode(string(&keys[role])?)?;
        ensure!(key.len() == 32 && seen.insert(key), "KEY_SEPARATION");
    }
    Ok(())
}

pub(super) fn acceptance(keys: &Value, p: &Value, envelope: &Value) -> Result<()> {
    let results = authenticate(keys, "monitor", "autonomyAcceptance", envelope)?;
    let cases = results["cases"].as_object().context("ACCEPTANCE")?;
    ensure!(
        results["delegation"] == digest(p)
            && results["scope"] == p["scope"]
            && results["profiles"] == digest(&p["profiles"])
            && results["version"] == p["version"]
            && cases.len() == 16
            && results["shadow"]["matched"] == true
            && results["shadow"]["writes"] == 0
            && text(&results["shadow"]["evidence"])
            && positive(&results["shadow"]["cases"]),
        "ACCEPTANCE"
    );
    let mut refs = HashSet::new();
    for id in 39..=54 {
        let r = cases.get(&format!("A{id}")).context("ACCEPTANCE")?;
        ensure!(
            r["result"] == "PASS"
                && text(&r["observer"])
                && text(&r["evidence"])
                && refs.insert(&r["evidence"]),
            "ACCEPTANCE"
        );
    }
    Ok(())
}

impl Worker {
    pub fn activate(&self, envelope: &Value, proof: &Value) -> Result<()> {
        let first = self.primary();
        let auth = first.auth();
        let now = first.services.now();
        let p = authenticate(&first.keys, "maintainer", "delegation", envelope)?;
        verify_roles(&first.keys)?;
        ensure!(
            text(&p["id"])
                && p["scope"] == auth.scope()
                && p["mode"] == first.config["mode"]
                && p["authorizer"] == first.keys["authorizer"]
                && p["sourceKey"] == first.keys["source"]
                && p["observer"] == first.keys["observer"]
                && text(&p["source"])
                && text(&p["unit"])
                && time(now)
                && now >= number(&p["issuedAt"])
                && now < number(&p["expiresAt"])
                && [
                    "issuedAt",
                    "expiresAt",
                    "version",
                    "interval",
                    "maxDelay",
                    "freshness",
                    "maxOrders",
                    "budget",
                    "reserve",
                    "causeLimit"
                ]
                .iter()
                .all(|k| positive(&p[k]))
                && p["researchBudget"] == 0
                && number(&p["reserve"]) <= number(&p["budget"]),
            "DELEGATION"
        );
        match p["mode"].as_str() {
            Some("local") => ensure!(self.local, "MODE"),
            Some("qualification") => ensure!(first.config["testRepository"] == true, "TEST_ONLY"),
            Some("auto") => acceptance(&first.keys, &p, proof)?,
            _ => bail!("MODE"),
        }
        if let Some(rules) = p.get("principles") {
            ensure!(
                array(rules).contains(&p["principle"])
                    && array(rules).iter().all(|r| r["kind"] == "principle"),
                "PRINCIPLES"
            );
        }
        let mut priorities = HashSet::new();
        let goals = p["goals"].as_object().context("GOALS")?;
        for (id, goal) in goals {
            ensure!(
                !id.is_empty()
                    && positive(&goal["priority"])
                    && priorities.insert(number(&goal["priority"]))
                    && positive(&goal["version"])
                    && text(&goal["metric"])
                    && text(&goal["audience"])
                    && text(&goal["guard"])
                    && text(&goal["target"])
                    && text(&goal["denominator"])
                    && text(&goal["baseline"])
                    && text(&goal["unit"])
                    && text(&goal["period"]),
                "GOALS"
            );
        }
        let profiles = p["profiles"].as_object().context("PROFILES")?;
        let mut signals = HashSet::new();
        ensure!(profiles.len() == self.factories.len(), "PROFILES");
        for (name, f) in &self.factories {
            let spec = profiles.get(name).context("PROFILE")?;
            let live = f.auth().health()?;
            let q = &spec["qualification"];
            let obs = &spec["observation"];
            ensure!(
                !live.is_null()
                    && live["q"] == *q
                    && q["configDigest"] == measure(&f.config, &Value::Null)?["configDigest"]
                    && spec["config"] == digest(&f.config)
                    && spec["files"] == f.config["allow"]
                    && (call(
                        "sameCriteria",
                        &[live["criteria"].clone(), spec["criteria"].clone()]
                    )? == true)
                    && number(&p["reserve"]) >= number(&f.config["runtime"]["budget"])
                    && text(&spec["signal"])
                    && signals.insert(&spec["signal"])
                    && text(&spec["cause"])
                    && text(&spec["hypothesis"])
                    && text(&spec["refutation"])
                    && text(&spec["goal"])
                    && text(&spec["nonGoals"])
                    && text(&spec["problem"])
                    && !array(&spec["criteria"]).is_empty()
                    && goals.contains_key(string(&spec["goalId"])?)
                    && text(&obs["method"])
                    && positive(&obs["within"])
                    && positive(&obs["minimum"])
                    && matches!(obs["kind"].as_str(), Some("api" | "usage"))
                    && text(&p["principle"]["id"])
                    && p["principle"]["kind"] == "principle",
                "PROFILE"
            );
        }
        first.ledger.atomic(|| {
            let old = first.ledger.last("delegation", &auth.scope())?;
            if old == *envelope {
                ensure!(
                    first.ledger.get("cancelled", &digest(&p))?.is_null(),
                    "CANCELLED"
                );
                return Ok(());
            }
            ensure!(
                number(&old["data"]["version"]) < number(&p["version"])
                    && first.ledger.last("slot", &auth.scope())?["key"].is_null()
                    && first.ledger.last("emergency", "all")? != true,
                "STALE_DELEGATION"
            );
            if !old.is_null() {
                self.disarm(&old["data"], "SUPERSEDED")?;
            }
            if p["mode"] == "auto" {
                first.ledger.put("acceptance", &digest(&p), proof)?;
            }
            first.ledger.append("delegation", &auth.scope(), envelope)?;
            self.schedule(&p, now, now)
        })
    }

    pub(super) fn schedule(&self, p: &Value, now: u64, next: u64) -> Result<()> {
        let deadline = next
            .checked_add(number(&p["maxDelay"]))
            .filter(|v| time(*v))
            .context("TIME")?;
        self.primary().ledger.append(
            "wake",
            string(&p["scope"])?,
            &json!({"at":now,"next":next,"deadline":deadline}),
        )
    }

    pub fn cancel(&self, reason: &str) -> Result<()> {
        let f = self.primary();
        f.ledger.atomic(|| self.disarm(&self.permit()?, reason))
    }

    pub fn emergency_stop(&self, reason: &str) -> Result<()> {
        let f = self.primary();
        f.ledger.atomic(|| {
            f.ledger.append("emergency", "all", &json!(true))?;
            self.disarm(&self.permit()?, reason)
        })
    }

    pub(super) fn disarm(&self, p: &Value, reason: &str) -> Result<()> {
        let f = self.primary();
        let id = digest(p);
        let scope = string(&p["scope"])?;
        if f.ledger.get("cancelled", &id)?.is_null() {
            f.ledger.put(
                "cancelled",
                &id,
                &json!({"at":f.services.now(),"reason":reason}),
            )?;
        }
        if let Some(key) = f.ledger.last("slot", scope)?["key"].as_str() {
            let assigned = f.ledger.get("assignment", key)?;
            if assigned["decision"]["delegation"] == id {
                f.auth().revoke(&assigned["decision"]["order"], reason)?;
            }
        }
        Ok(())
    }

    pub fn check_schedule(&self) -> Result<()> {
        let f = self.primary();
        let ok = f.ledger.atomic(|| {
            let p = self.permit()?;
            if current(&f.auth(), &json!(digest(&p)), f.services.now()).is_err() {
                self.disarm(&p, "INACTIVE")?;
                return Ok(false);
            }
            Ok(true)
        })?;
        ensure!(ok, "DELEGATION_STOPPED");
        Ok(())
    }
}
