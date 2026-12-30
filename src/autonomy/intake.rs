use super::*;
use std::{cmp::Reverse, collections::BTreeSet};

fn rank(c: &Value) -> (u64, Reverse<u64>, u64, &str) {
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

fn normalize(s: &Value) -> Result<BTreeMap<String, Value>> {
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
    pub(super) fn intake(&self, p: &Value) -> Result<Value> {
        self.evaluate(p, None)
    }

    pub(super) fn evaluate(&self, p: &Value, at: Option<u64>) -> Result<Value> {
        let f = self.primary();
        let signed = self.env.snapshot(p)?;
        let s = authenticate(&f.keys, "source", "snapshot", &signed)?;
        let now = f.services.now();
        let base = crate::github::oid(&s["base"])?;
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
            let links = f
                .ledger
                .last("unmet", &digest(&json!([scope, spec["cause"]])))?;
            let parent = if links["profile"] != *name {
                links
            } else {
                Value::Null
            };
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
            let goal = &p["goals"][string(&spec["goalId"])?];
            let cause = digest(&json!([scope, spec["cause"]]));
            let mut proof = Value::Null;
            let reason = if !history.is_null() && history["retry"] != true {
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
                match target.candidate.reproduce(&order) {
                    Ok(v) => {
                        proof = v;
                        "PROPOSE"
                    }
                    Err(e) if e.to_string() == "NOT_REPRODUCED" => "DECLINE",
                    Err(e) if e.to_string() == "REGRESSION" => "DEFER",
                    Err(e) => return Err(e),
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
        let selected = winner(&items).map(|c| &c["id"]);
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
                && latest["snapshot"]["data"]["claimed"] == s["snapshot"]["data"]["claimed"],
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
        f.ledger.append("intake", string(&p["scope"])?, selection)
    }
}
