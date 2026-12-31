use super::*;
use crate::readiness::{Code, Finding, Stage, assess, inspect};
use std::{cmp::Reverse, collections::BTreeSet};

#[derive(Debug)]
struct ScanFailure {
    reason: &'static str,
    assessment: Value,
}

impl std::fmt::Display for ScanFailure {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.reason)
    }
}

impl std::error::Error for ScanFailure {}

fn unavailable(subject: &str) -> Value {
    assess(
        Stage::Adoption,
        true,
        vec![Finding::new(Code::EvidenceUnavailable).at(subject)],
    )
}

pub(super) fn held(error: &anyhow::Error) -> Value {
    let reason = error.to_string();
    let mut result = json!({"result":"HELD","reason":reason});
    if let Some(failure) = error.downcast_ref::<ScanFailure>() {
        result["readiness"] = failure.assessment.clone();
    } else if matches!(
        reason.as_str(),
        "SOURCE"
            | "INCOMPLETE"
            | "MANIFEST"
            | "RECORDS"
            | "SOURCE_RECORD"
            | "SOURCE_ROLLBACK"
            | "SOURCE_CONFLICT"
            | "AUTHENTICATION"
    ) {
        result["readiness"] = unavailable("snapshot");
    }
    result
}

fn describe(mut assessment: Value, id: &str, version: u64, order: &Value) -> Value {
    assessment["proposal"] = json!({"id":id,"version":version});
    assessment["orderDigest"] = digest(order).into();
    assessment
}

fn assessments(p: &Value, selection: &Value, reference: &str) -> Result<Value> {
    let guidance = call("advise", &[json!(principles(p)), json!(false)])?;
    let mut candidates: Vec<_> = array(&selection["candidates"]).iter().collect();
    candidates.sort_by(|a, b| {
        (a["reason"] != "PROPOSE", rank(a)).cmp(&(b["reason"] != "PROPOSE", rank(b)))
    });
    let rows = candidates
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let selected = item["id"] == selection["selected"];
            let issue = match item["reason"].as_str() {
                Some("PROPOSE") if selected => None,
                Some("PROPOSE") => Some(Code::Busy),
                Some("DECLINE") if guidance == "DECLINE" => Some(Code::Decline),
                Some("DECLINE") => Some(Code::NotReproduced),
                Some("DEFER") => Some(Code::Regression),
                Some("ESCALATE") => Some(Code::Escalate),
                Some("CLAIMED") => Some(Code::Claimed),
                Some("PROCESSED") => Some(Code::Processed),
                Some("CAUSE_LIMIT") => Some(Code::CauseLimit),
                _ => bail!("SELECTION"),
            };
            let assessment = assess(
                Stage::Adoption,
                true,
                issue.into_iter().map(Finding::new).collect(),
            );
            let mut row = describe(
                assessment,
                string(&item["id"])?,
                number(&item["version"]),
                &item["order"],
            );
            row["unchecked"] = if !item["proof"].is_null()
                || matches!(issue, Some(Code::NotReproduced | Code::Regression))
            {
                json!(["APPROVAL_PLAN"])
            } else {
                json!(["BASE_EXPRESSION", "REPRODUCTION", "APPROVAL_PLAN"])
            };
            row["selectionRef"] = reference.into();
            row["selected"] = selected.into();
            row["recommendation"] = item["reason"].clone();
            row["rank"] = json!((item["reason"] == "PROPOSE").then_some(index + 1));
            for field in ["profile", "priority", "impact", "firstSeen"] {
                row[field] = item[field].clone();
            }
            Ok(row)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(rows.into())
}

pub(super) fn rank(c: &Value) -> (u64, Reverse<u64>, u64, &str) {
    (
        number(&c["priority"]),
        Reverse(number(&c["impact"])),
        number(&c["firstSeen"]),
        c["id"].as_str().unwrap_or_default(),
    )
}

pub(super) fn winner(candidates: &[Value]) -> Option<&Value> {
    candidates
        .iter()
        .filter(|c| c["reason"] == "PROPOSE")
        .min_by_key(|c| rank(c))
}

pub(super) fn validate_snapshot(p: &Value, s: &Value, now: u64) -> Result<()> {
    ensure!(
        s["source"] == p["source"]
            && s["scope"] == p["scope"]
            && s["delegation"] == digest(p)
            && s["from"] == p["issuedAt"]
            && number(&s["from"]) <= number(&s["until"])
            && number(&s["until"]) <= now
            && now - number(&s["until"]) < number(&p["freshness"])
            && s["claimed"].is_array()
            && array(&s["claimed"]).iter().all(text),
        "SOURCE"
    );
    Ok(())
}

pub(super) fn claims(s: &Value) -> BTreeSet<&str> {
    array(&s["claimed"])
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

pub(super) fn normalize(s: &Value) -> Result<BTreeMap<String, Value>> {
    let expected = s["ids"].as_array().context("MANIFEST")?;
    let ids: BTreeSet<_> = expected.iter().map(string).collect::<Result<_>>()?;
    let mut rows = BTreeMap::new();
    for row in s["records"].as_array().context("RECORDS")? {
        let id = string(&row["id"])?;
        ensure!(
            text(&row["signal"])
                && text(&row["ref"])
                && positive(&row["revision"])
                && positive(&row["at"])
                && number(&row["at"]) >= number(&s["from"])
                && number(&row["at"]) <= number(&s["until"]),
            "SOURCE_RECORD"
        );
        ensure!(
            rows.insert(id.to_owned(), row.clone())
                .is_none_or(|old| old == *row),
            "SOURCE_CONFLICT"
        );
    }
    ensure!(
        s["complete"] == true
            && s["terminal"] == true
            && ids.len() == expected.len()
            && rows.keys().map(String::as_str).eq(ids),
        "INCOMPLETE"
    );
    Ok(rows)
}

fn principles(p: &Value) -> Vec<Value> {
    p.get("principles")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| vec![p["principle"].clone()])
}

pub(super) fn feedback(
    ledger: &crate::ledger::Ledger,
    cause: &str,
    profile: &str,
    rule: &Value,
    goal: &Value,
) -> Result<(Value, bool)> {
    let history = ledger.history("unmet", cause)?;
    let mut parent = Value::Null;
    for event in array(&history).iter().rev() {
        let key = string(&event["key"])?;
        if ledger.last("follow", key)? != *event {
            continue;
        }
        let prior = ledger.get("assignment", key)?;
        let selected = array(&prior["selection"]["candidates"])
            .iter()
            .find(|item| item["id"] == prior["decision"]["id"])
            .context("SELECTION")?;
        let dependency = array(&selected["experiment"]["proposal"]["dependencies"])
            .iter()
            .find(|item| item["kind"] == "goal")
            .context("GOALS")?;
        if dependency["id"] != rule["goalId"] || prior["goal"] != *goal {
            continue;
        }
        if parent.is_null() && event["profile"] != profile {
            parent = event.clone();
        }
        if prior["decision"]["reason"] == rule["hypothesis"] {
            return Ok((parent, true));
        }
    }
    Ok((parent, false))
}

fn proposal(spec: &Value, p: &Value, order: &Value, candidate: &Value, now: u64) -> Result<Value> {
    let goal = &p["goals"][string(&spec["goalId"])?];
    let mut g = goal.clone();
    g["id"] = spec["goalId"].clone();
    g["kind"] = "goal".into();
    let mut dependencies = principles(p);
    g["parents"] = dependencies
        .iter()
        .map(|rule| rule["id"].clone())
        .collect::<Vec<_>>()
        .into();
    g["owner"] = p["id"].clone();
    let mut subgoal = g.clone();
    subgoal["id"] = candidate["id"].clone();
    subgoal["parents"] = json!([g["id"]]);
    subgoal["kind"] = "subgoal".into();
    subgoal["target"] = spec["goal"].clone();
    let completed = array(&candidate["proof"]["regression"]).len() + 1;
    let plan = json!({"hypothesis":spec["hypothesis"],"baseline":spec["problem"],"alternative":spec["goal"],
        "refutation":spec["refutation"],"metric":goal["metric"],"unit":"failures","population":goal["audience"],
        "completed":completed,"repeats":1,"reference":1,"tolerance":0,"budget":1,"stop":spec["refutation"]});
    let deadline = now
        .checked_add(number(&spec["observation"]["within"]))
        .filter(|t| time(*t))
        .context("TIME")?;
    dependencies.extend([g, subgoal.clone()]);
    let data = json!({"id":candidate["id"],"version":candidate["version"],"previous":candidate["previous"],
        "source":candidate["id"],"obtainedAt":now,"audience":goal["audience"],"hypothesis":spec["hypothesis"],
        "reason":order["problem"],"reconsider":spec["refutation"],"roots":[subgoal["id"]],
        "dependencies":dependencies,"evidence":candidate["sources"],"parent":candidate["parent"],
        "runs":[{"round":1,"planDigest":digest(&plan),"cost":0,"evidence":digest(&candidate["proof"]),
            "completed":completed,"sensitive":true,"metric":plan["metric"],"failures":0,"regression":false}],
        "observation":{"owner":p["observer"],"method":spec["observation"]["method"],"deadline":deadline}});
    Ok(json!({"plan":plan,"proposal":data}))
}

impl Worker {
    /// The host must authorize access to this scope before exposing the candidate list.
    pub fn candidate_readiness(&self, selection_ref: &str) -> Result<Value> {
        let f = self.primary();
        let key = digest(&json!([f.auth().scope(), selection_ref]));
        let rows = f.ledger.last("readiness", &key)?;
        ensure!(rows.is_array(), "SELECTION");
        Ok(rows)
    }

    pub(super) fn intake(&self, p: &Value) -> Result<Value> {
        self.evaluate(p, None)
    }

    pub(super) fn evaluate(&self, p: &Value, at: Option<u64>) -> Result<Value> {
        let f = self.primary();
        let signed = self.env.snapshot(p).context("SOURCE")?;
        let s = authenticate(&f.keys, "source", "snapshot", &signed)?;
        let now = f.services.now();
        let base = crate::github::oid(&s["base"])?;
        validate_snapshot(p, &s, now)?;
        let normalized = normalize(&s);
        if normalized.is_err() {
            let mut seen = BTreeSet::new();
            let duplicates: Vec<_> = array(&s["records"])
                .iter()
                .filter_map(|row| row["id"].as_str())
                .filter(|id| !seen.insert(*id))
                .collect();
            let missing: Vec<_> = array(&s["ids"])
                .iter()
                .filter_map(Value::as_str)
                .filter(|id| !seen.contains(id))
                .collect();
            f.ledger.append(
                "incomplete",
                &f.auth().scope(),
                &json!({"at":now,"snapshot":signed,
                "missing":missing,"duplicates":duplicates}),
            )?;
        }
        let rows = normalized?;
        let scope = string(&p["scope"])?;
        let old = f.ledger.last("intake", scope)?;
        if old["delegation"] == s["delegation"] {
            ensure!(
                number(&old["until"]) <= number(&s["until"]),
                "SOURCE_ROLLBACK"
            );
            for prior in array(&old["rows"]) {
                let item = rows.get(string(&prior["id"])?).context("INCOMPLETE")?;
                ensure!(
                    number(&item["revision"]) >= number(&prior["revision"]),
                    "SOURCE_ROLLBACK"
                );
            }
        }
        let guidance = call("advise", &[json!(principles(p)), json!(false)])?;
        let slot = f.ledger.last("slot", scope)?;
        let held = match slot["key"].as_str() {
            Some(key) => f.ledger.get("assignment", key)?,
            None => Value::Null,
        };
        let mut items = Vec::new();
        let profiles = p["profiles"].as_object().context("PROFILES")?;
        for (name, spec) in profiles {
            let target = self.factory(name)?;
            let goal = &p["goals"][string(&spec["goalId"])?];
            let cause = digest(&json!([scope, spec["cause"]]));
            let (parent, repeated) = feedback(&f.ledger, &cause, name, spec, goal)?;
            let mut sources: Vec<Value> = rows
                .values()
                .filter(|r| r["signal"] == spec["signal"])
                .cloned()
                .collect();
            if !parent.is_null() {
                sources.push(parent.clone());
            }
            if sources.is_empty() {
                continue;
            }
            let id = digest(&json!([scope, spec["cause"], name]));
            let history = f.ledger.last("candidate", &id)?;
            let version = number(&history["version"]) + 1;
            let order = json!({"v":1,"repo":f.config["repo"],"target":f.config["target"],"base":base,
                "workId":digest(&json!([scope,id,version])),"problem":spec["problem"],"goal":spec["goal"],
                "nonGoals":spec["nonGoals"],"files":spec["files"],"criteria":spec["criteria"]});
            ensure!(
                crate::order::parse(&order.to_string()).as_ref() == Some(&order),
                "ORDER"
            );
            let first = sources
                .iter()
                .map(|r| number(&r["at"]))
                .min()
                .context("OBSERVATION")?;
            let mut proof = Value::Null;
            let reason = if repeated || !history.is_null() && history["retry"] != true {
                "PROCESSED"
            } else if array(&s["claimed"]).contains(&spec["signal"]) {
                "CLAIMED"
            } else if number(&f.ledger.last("cause", &cause)?)
                .saturating_sub(u64::from(held["cause"] == cause))
                >= number(&p["causeLimit"])
            {
                "CAUSE_LIMIT"
            } else if guidance == "DECLINE" {
                "DECLINE"
            } else if guidance == "ESCALATE" {
                "ESCALATE"
            } else {
                let head = target.github.target_head(&order).ok();
                let issues = inspect(&target.candidate, &target.config, &order, head.as_deref());
                if !issues.is_empty() {
                    return Err(ScanFailure {
                        reason: "STATIC_DIAGNOSIS",
                        assessment: describe(
                            assess(Stage::Adoption, true, issues),
                            &id,
                            version,
                            &order,
                        ),
                    }
                    .into());
                }
                match target.candidate.reproduce(&order) {
                    Ok(v) => {
                        proof = v;
                        "PROPOSE"
                    }
                    Err(e) if e.to_string() == "NOT_REPRODUCED" => "DECLINE",
                    Err(e) if e.to_string() == "REGRESSION" => "DEFER",
                    Err(_) => {
                        return Err(ScanFailure {
                            reason: "REPRODUCTION_UNAVAILABLE",
                            assessment: describe(unavailable("reproduction"), &id, version, &order),
                        }
                        .into());
                    }
                }
            };
            let mut c = json!({"id":id,"profile":name,"order":order,"goal":goal,"cause":cause,"parent":parent,
                "priority":goal["priority"],"impact":sources.len(),"firstSeen":first,"version":version,
                "previous":history["version"],"reason":reason,"sources":sources,"proof":proof});
            if reason == "PROPOSE" {
                c["experiment"] = proposal(spec, p, &order, &c, at.unwrap_or(number(&s["until"])))?;
            }
            items.push(c);
        }
        items.sort_by_key(|c| c["id"].as_str().unwrap_or_default().to_owned());
        let selected = product::ranked(&items)?.first().map(|c| &c["id"]);
        Ok(
            json!({"delegation":digest(p),"base":base,"until":s["until"],"snapshot":signed,
            "rows":rows.into_values().collect::<Vec<_>>(),"candidates":items,"selected":selected}),
        )
    }

    pub(super) fn recheck(&self, p: &Value, s: &Value) -> Result<()> {
        let latest = self.evaluate(p, Some(number(&s["until"])))?;
        ensure!(
            latest["base"] == s["base"]
                && latest["selected"] == s["selected"]
                && latest["rows"] == s["rows"]
                && latest["candidates"] == s["candidates"]
                && claims(&latest["snapshot"]["data"]) == claims(&s["snapshot"]["data"]),
            "STALE_SELECTION"
        );
        Ok(())
    }

    pub(super) fn save_intake(&self, p: &Value, selection: &Value) -> Result<()> {
        let f = self.primary();
        for row in array(&selection["rows"]) {
            let key = digest(&json!([p["source"], row["id"], row["revision"]]));
            let old = f.ledger.get("source", &key)?;
            if old.is_null() {
                f.ledger.put("source", &key, row)?;
                f.ledger.put(
                    "origin",
                    &key,
                    &json!({"issuer":p["sourceKey"],"received":f.services.now(),
                    "digest":digest(row),"snapshot":digest(&selection["snapshot"])}),
                )?;
            } else {
                ensure!(old == *row, "SOURCE_CONFLICT");
            }
        }
        let reference = digest(selection);
        let key = digest(&json!([p["scope"], reference]));
        let rows = assessments(p, selection, &reference)?;
        if f.ledger.last("readiness", &key)? != rows {
            f.ledger.append("readiness", &key, &rows)?;
        }
        f.ledger.append("intake", string(&p["scope"])?, selection)
    }
}
