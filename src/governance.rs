use crate::{authority::Authority, call, canonical_json, digest, key_of};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, Params, Row, params};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub struct Governance<'a> {
    pub(crate) auth: Authority<'a>,
}

pub(crate) fn time(n: u64) -> bool {
    (1..=9_007_199_254_740_991).contains(&n)
}

pub(crate) fn positive(v: &Value) -> bool {
    v.as_u64().is_some_and(time)
}

pub(crate) fn number(v: &Value) -> u64 {
    v.as_u64().unwrap_or_default()
}

pub(crate) fn text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

pub(crate) fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn fields(v: &Value, names: &[&str]) -> bool {
    names.iter().all(|&name| text(&v[name]))
}

fn versioned(v: &Value) -> bool {
    text(&v["id"]) && positive(&v["version"])
}

pub(crate) fn key(v: &Value) -> String {
    canonical_json(&json!([v["id"], v["version"]]))
}

fn diagnosed(v: &Value) -> bool {
    matches!(
        v["cause"].as_str(),
        Some("implementation" | "specification" | "constraint" | "observation")
    ) && fields(v, &["evidence", "reproduction", "actual"])
}

fn affected(root: &Value, id: &Value, parents: &Value) -> Result<bool> {
    Ok(call(
        "affected",
        &[root.clone(), id.clone(), parents.clone(), json!([])],
    )? == true)
}

fn dependencies(p: &Value) -> Result<Option<Value>> {
    let roots = array(&p["roots"]);
    let entries = array(&p["dependencies"]);
    if roots.is_empty() || entries.is_empty() {
        return Ok(None);
    }
    let mut nodes = HashMap::new();
    let mut parents = json!({});
    for n in entries {
        if !versioned(n)
            || !fields(n, &["audience", "owner"])
            || !n["parents"].is_array()
            || nodes.insert(&n["id"], n).is_some()
        {
            return Ok(None);
        }
        parents[n["id"].as_str().context("R24")?] = n["parents"].clone();
    }
    for root in roots {
        if !nodes.get(root).is_some_and(|n| n["kind"] == "subgoal")
            || affected(root, &Value::Null, &parents)?
        {
            return Ok(None);
        }
    }
    for n in entries {
        let mut reachable = false;
        for root in roots {
            if affected(root, &n["id"], &parents)? {
                reachable = true;
                break;
            }
        }
        if !reachable {
            return Ok(None);
        }
        let links = array(&n["parents"]);
        let kind = match n["kind"].as_str() {
            Some("principle") => {
                if !links.is_empty()
                    || !positive(&n["priority"])
                    || !n["prohibited"].is_boolean()
                    || !fields(n, &["scope", "prohibitions", "choice", "reconsider"])
                {
                    return Ok(None);
                }
                continue;
            }
            Some("goal") => "principle",
            Some("subgoal") => "goal",
            _ => return Ok(None),
        };
        if links.is_empty()
            || !links
                .iter()
                .all(|id| nodes.get(id).is_some_and(|v| v["kind"] == kind))
            || !fields(
                n,
                &[
                    "metric",
                    "unit",
                    "denominator",
                    "baseline",
                    "target",
                    "guard",
                    "period",
                ],
            )
        {
            return Ok(None);
        }
    }
    Ok(Some(parents))
}

fn recommendation(p: &Value, selection: &Value, comparison: &Value) -> &'static str {
    if selection == "ESCALATE" {
        "ESCALATE"
    } else if selection == "DECLINE" || p["resolved"] == true || comparison == "NOT_SUPPORTED" {
        "DECLINE"
    } else if comparison != "SUPPORTED"
        || !fields(&p["observation"], &["method", "owner"])
        || !positive(&p["observation"]["deadline"])
    {
        "DEFER"
    } else {
        "PROPOSE"
    }
}

fn decode(row: &Row<'_>, index: usize) -> Result<Value> {
    Ok(serde_json::from_str(&row.get::<_, String>(index)?)?)
}

pub(crate) fn observed_outcome(reports: &[Value]) -> Option<&'static str> {
    if reports.iter().any(|r| r["action"] == "SUSPENDED") {
        return Some("SUSPENDED");
    }
    let timely = |action: &str| {
        reports
            .iter()
            .any(|r| r["evaluated"] == true && r["action"] == action)
    };
    match (timely("OBSERVED"), timely("REEVALUATE")) {
        (true, true) => Some("REVIEW"),
        (true, false) => Some("OBSERVED"),
        (false, true) => Some("REEVALUATE"),
        _ if reports.iter().any(|r| r["type"] == "DEADLINE") => Some("NO_EXPANSION"),
        _ => None,
    }
}

impl Governance<'_> {
    fn db(&self) -> &Connection {
        &self.auth.ledger.db
    }

    pub fn initialize(&self) -> Result<()> {
        self.auth.ledger.atomic(|| {
            self.db().execute_batch("
                CREATE TABLE IF NOT EXISTS gov_plans(k TEXT PRIMARY KEY, plan TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_proposals(k TEXT PRIMARY KEY, record TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_decisions(k TEXT PRIMARY KEY, work TEXT UNIQUE, record TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_invalidations(
                    k TEXT, dependency TEXT, reason TEXT NOT NULL, PRIMARY KEY(k, dependency));
                CREATE TABLE IF NOT EXISTS gov_tracking(
                    k TEXT PRIMARY KEY, work TEXT UNIQUE NOT NULL, scope TEXT NOT NULL, class TEXT NOT NULL, record TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_observations(id TEXT PRIMARY KEY, k TEXT NOT NULL, record TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_config(target TEXT PRIMARY KEY, baseline TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS gov_runs(target TEXT, record TEXT, PRIMARY KEY(target, record));
                CREATE TABLE IF NOT EXISTS gov_results(
                    target TEXT, ref TEXT, record TEXT NOT NULL, PRIMARY KEY(target, ref));
                CREATE TABLE IF NOT EXISTS gov_improvements(k TEXT PRIMARY KEY, record TEXT NOT NULL);
            ")?;
            for table in ["plans", "proposals", "decisions", "invalidations", "tracking", "observations",
                "config", "runs", "results", "improvements"] {
                for op in ["UPDATE", "DELETE"] {
                    self.db().execute_batch(&format!(
                        "CREATE TRIGGER IF NOT EXISTS immutable_gov_{table}_{op}
                         BEFORE {op} ON gov_{table} BEGIN SELECT RAISE(ABORT,'APPEND_ONLY'); END;"
                    ))?;
                }
            }
            Ok(())
        })
    }

    fn ready(&self) -> Result<()> {
        if !self.db().table_exists(None, "gov_proposals")? {
            ensure!(!self.db().is_readonly("main")?, "MISSING_GOVERNANCE");
            self.initialize()?;
        }
        Ok(())
    }

    fn one(&self, sql: &str, id: &str) -> Result<Value> {
        self.ready()?;
        let raw: Option<String> = self
            .db()
            .query_row(sql, [id], |row| row.get(0))
            .optional()?;
        Ok(raw
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or(Value::Null))
    }

    fn rows<T>(
        &self,
        sql: &str,
        params: impl Params,
        mut convert: impl FnMut(&Row<'_>) -> Result<T>,
    ) -> Result<Vec<T>> {
        self.ready()?;
        let mut stmt = self.db().prepare(sql)?;
        let mut cursor = stmt.query(params)?;
        let mut items = Vec::new();
        while let Some(row) = cursor.next()? {
            items.push(convert(row)?);
        }
        Ok(items)
    }

    pub fn plan_experiment(&self, proposal: &Value, plan: &Value) -> Result<Value> {
        ensure!(
            versioned(proposal)
                && fields(
                    plan,
                    &[
                        "hypothesis",
                        "baseline",
                        "alternative",
                        "refutation",
                        "metric",
                        "unit",
                        "population",
                        "stop"
                    ]
                )
                && ["completed", "repeats", "budget"]
                    .iter()
                    .all(|&k| positive(&plan[k]))
                && ["reference", "tolerance"]
                    .iter()
                    .all(|&k| plan[k].as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)),
            "R27 invalid experiment"
        );
        self.auth.ledger.atomic(|| {
            let k = key(proposal);
            let prior = self.one("SELECT plan FROM gov_plans WHERE k=?", &k)?;
            if !prior.is_null() {
                return Ok(if prior == *plan {
                    digest(plan).into()
                } else {
                    "CONFLICT".into()
                });
            }
            if !self.get(proposal)?.is_null() {
                return Ok("CONFLICT".into());
            }
            self.db().execute(
                "INSERT INTO gov_plans VALUES (?,?)",
                params![k, canonical_json(plan)],
            )?;
            Ok(digest(plan).into())
        })
    }

    pub fn get(&self, proposal: &Value) -> Result<Value> {
        self.get_by_key(&key(proposal))
    }

    fn get_by_key(&self, k: &str) -> Result<Value> {
        let mut record = self.one("SELECT record FROM gov_proposals WHERE k=?", k)?;
        if record.is_null() {
            return Ok(record);
        }
        record["decision"] = self.one("SELECT record FROM gov_decisions WHERE k=?", k)?;
        record["tracking"] = self.one("SELECT record FROM gov_tracking WHERE k=?", k)?;
        record["invalidations"] = self.rows(
            "SELECT dependency,reason FROM gov_invalidations WHERE k=? ORDER BY rowid", [k],
            |row| Ok(json!({"dependency":row.get::<_,String>(0)?, "reason":row.get::<_,String>(1)?}))
        )?.into();
        record["observations"] = self.observations(k)?.into();
        Ok(record)
    }

    pub fn submit(&self, p: &Value) -> Result<Value> {
        self.register(p, false)
    }

    pub(crate) fn submit_delegated(&self, p: &Value) -> Result<Value> {
        self.register(p, true)
    }

    fn register(&self, p: &Value, delegated: bool) -> Result<Value> {
        ensure!(
            versioned(p)
                && fields(
                    p,
                    &["source", "audience", "hypothesis", "reason", "reconsider"]
                )
                && positive(&p["obtainedAt"]),
            "R25 missing proposal metadata"
        );
        self.auth.ledger.atomic(|| {
            let prior = self.get(p)?;
            if !prior.is_null() {
                let accepted = prior["decision"]["decision"] == "ACCEPT";
                let decision = if !accepted {
                    prior["decision"]["decision"].clone()
                } else if !array(&prior["invalidations"]).is_empty() {
                    "HELD".into()
                } else {
                    Value::Null
                };
                let previous = json!({"digest":digest(&prior["proposal"]),"decision":decision});
                return call("referral", &[previous, digest(p).into(), accepted.into()]);
            }
            let version = number(&p["version"]);
            if version > 1
                && (p["previous"] != version - 1
                    || self
                        .get(&json!({"id":p["id"], "version":version-1}))?
                        .is_null())
            {
                return Ok("CONFLICT".into());
            }
            let k = key(p);
            let plan = self.one("SELECT plan FROM gov_plans WHERE k=?", &k)?;
            let comparison = if plan["hypothesis"] == p["hypothesis"] {
                let mut measured = plan.clone();
                measured["digest"] = digest(&plan).into();
                call("compareExperiment", &[measured, p["runs"].clone()])?
            } else {
                "INSUFFICIENT".into()
            };
            let selection = if dependencies(p)?.is_some() {
                let principles: Vec<_> = array(&p["dependencies"])
                    .iter()
                    .filter(|n| n["kind"] == "principle")
                    .collect();
                call(
                    "advise",
                    &[json!(principles), p["changesPrinciple"].clone()],
                )?
            } else {
                "ESCALATE".into()
            };
            let record = json!({
                "proposal": p, "plan": plan, "comparison": comparison, "selection": selection,
                "recommendation": recommendation(p, &selection, &comparison)
            });
            self.db().execute(
                "INSERT INTO gov_proposals VALUES (?,?)",
                params![k, canonical_json(&record)],
            )?;
            if !delegated {
                let assessment = crate::individual::adoption(&record, &Value::Null, vec![]);
                self.auth.ledger.append("readiness", &k, &assessment)?;
            }
            call("referral", &[Value::Null, digest(p).into(), false.into()])
        })
    }

    fn current(&self, next: &[Value]) -> Result<bool> {
        let accepted = self.rows(
            "SELECT k FROM gov_decisions WHERE work IS NOT NULL",
            [],
            |row| Ok(row.get::<_, String>(0)?),
        )?;
        for k in accepted {
            let prior = self.get_by_key(&k)?;
            for old in array(&prior["proposal"]["dependencies"]) {
                let Some(new) = next.iter().find(|n| n["id"] == old["id"]) else {
                    continue;
                };
                let changed = array(&prior["invalidations"])
                    .iter()
                    .any(|v| v["dependency"] == old["id"]);
                if (changed && number(&new["version"]) <= number(&old["version"]))
                    || (!changed && new != old)
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    pub fn decide(&self, human: &Value) -> Result<Value> {
        ensure!(
            human.get("delegation").is_none()
                && (human["decision"] != "ACCEPT"
                    || self
                        .auth
                        .ledger
                        .get("assignment", &key_of(&human["order"]))?
                        .is_null()),
            "RESERVED"
        );
        self.record_decision(human)
    }

    pub(crate) fn delegated(&self, signed: &Value) -> Result<Value> {
        let data =
            crate::integrity::authenticate(self.auth.keys, "authorizer", "adoption", signed)?;
        let assignment = self
            .auth
            .ledger
            .get("assignment", &key_of(&data["order"]))?;
        ensure!(
            assignment["decision"] == data && data["decision"] == "ACCEPT",
            "ADOPTION"
        );
        let mut record = data;
        record["signedAdoption"] = signed.clone();
        self.record_decision(&record)
    }

    fn record_decision(&self, human: &Value) -> Result<Value> {
        let accepted = human["decision"] == "ACCEPT";
        ensure!(
            versioned(human)
                && fields(human, &["owner", "reason"])
                && positive(&human["at"])
                && (accepted
                    || (matches!(human["decision"].as_str(), Some("DECLINE" | "DEFER"))
                        && human.get("order").is_none())),
            "R25 invalid decision"
        );
        self.auth.ledger.atomic(|| {
            let prior = self.get(human)?;
            let p = &prior["proposal"];
            if prior.is_null() || number(&human["at"]) < number(&p["obtainedAt"]) {
                return Ok("HELD".into());
            }
            let result = if accepted {
                call("referral", &[Value::Null, Value::Null, true.into()])?
            } else {
                human["decision"].clone()
            };
            let invalid = !array(&prior["invalidations"]).is_empty();
            if !prior["decision"].is_null() {
                return Ok(if prior["decision"] != *human {
                    "CONFLICT".into()
                } else if accepted && invalid {
                    "HELD".into()
                } else {
                    result
                });
            }
            let order = &human["order"];
            let draft = self.auth.ledger.last("orderDraft", &key(p))?;
            if accepted
                && !draft.is_null()
                && (draft["order"] != *order
                    || draft["orderDigest"] != digest(order)
                    || draft["scope"] != self.auth.scope()
                    || human.get("delegation").is_some())
            {
                return Ok("CONFLICT".into());
            }
            if accepted
                && (prior["recommendation"] != "PROPOSE"
                    || invalid
                    || call("parseOrder", &[canonical_json(order).into()])?.is_null()
                    || !self.current(array(&p["dependencies"]))?
                    || number(&p["observation"]["deadline"]) <= number(&human["at"]))
            {
                return Ok("HELD".into());
            }
            let work = accepted.then(|| key_of(order));
            if let Some(id) = &work {
                if !self
                    .one("SELECT record FROM gov_decisions WHERE work=?", id)?
                    .is_null()
                {
                    return Ok("CONFLICT".into());
                }
            }
            self.db().execute(
                "INSERT INTO gov_decisions VALUES (?,?,?)",
                params![key(human), work, canonical_json(human)],
            )?;
            Ok(result)
        })
    }

    pub(crate) fn decision_for(&self, key: &str) -> Result<Value> {
        self.one("SELECT record FROM gov_decisions WHERE work=?", key)
    }

    pub(crate) fn superseded(&self, order: &Value) -> Result<bool> {
        let d = self.decision_for(&key_of(order))?;
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM gov_decisions
             WHERE work IS NOT NULL AND json_extract(record,'$.id')=?
             AND json_extract(record,'$.version')>?)",
            params![d["id"].as_str().context("DECISION")?, number(&d["version"])],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn accepted(&self, order: &Value) -> Result<Value> {
        let human = self.decision_for(&key_of(order))?;
        if human.is_null() || human["order"] != *order {
            return Ok(Value::Null);
        }
        self.get(&human)
    }

    pub fn material(&self, order: &Value) -> Result<Value> {
        let prior = self.accepted(order)?;
        if prior.is_null() || !array(&prior["invalidations"]).is_empty() {
            return Ok(Value::Null);
        }
        Ok([
            "proposal",
            "plan",
            "comparison",
            "selection",
            "recommendation",
            "decision",
        ]
        .into_iter()
        .map(|k| (k.to_owned(), prior[k].clone()))
        .collect())
    }

    pub fn change(&self, id: &str, reason: &str) -> Result<Value> {
        ensure!(
            !id.trim().is_empty() && !reason.trim().is_empty(),
            "R24 invalid change"
        );
        self.auth.ledger.atomic(|| {
            let proposals = self.rows(
                "SELECT k, record FROM gov_proposals ORDER BY rowid",
                [],
                |row| Ok((row.get::<_, String>(0)?, decode(row, 1)?)),
            )?;
            let mut work = Vec::new();
            for (k, record) in proposals {
                let p = &record["proposal"];
                if let Some(parents) = dependencies(p)? {
                    let mut linked = false;
                    for root in array(&p["roots"]) {
                        if affected(root, &json!(id), &parents)? {
                            linked = true;
                            break;
                        }
                    }
                    if !linked {
                        continue;
                    }
                }
                let added = self.db().execute(
                    "INSERT OR IGNORE INTO gov_invalidations VALUES (?,?,?)",
                    params![k, id, reason],
                )?;
                let human = self.one("SELECT record FROM gov_decisions WHERE k=?", &k)?;
                let order = &human["order"];
                if added > 0 && !order.is_null() {
                    self.auth.revoke(order, reason)?;
                    work.push(json!({"repo":order["repo"],"workId":order["workId"]}));
                }
            }
            Ok(work.into())
        })
    }

    pub fn track(&self, order: &Value, tracking: &Value) -> Result<Value> {
        let allow = array(&tracking["allow"]);
        ensure!(
            fields(tracking, &["merge", "changeClass"])
                && !allow.is_empty()
                && allow.iter().all(text)
                && array(&order["files"]).iter().all(|f| allow.contains(f)),
            "R22 invalid scope"
        );
        self.auth.ledger.atomic(|| {
            let prior = self.accepted(order)?;
            ensure!(!prior.is_null(), "R22 unknown order");
            let observation = &prior["proposal"]["observation"];
            let scope = format!("{}/{}",order["repo"],order["target"].as_str().context("R22")?);
            let work = key_of(order);
            let now = number(&tracking["confirmedAt"]);
            let confirmed = (time(now) && now >= number(&prior["decision"]["at"])).then_some(now);
            let class = tracking["changeClass"].as_str().context("R22")?;
            let record = json!({"work":work,"scope":scope,"changeClass":class,"allow":allow,
                "merge":tracking["merge"],"deadline":observation["deadline"],"method":observation["method"],
                "owner":observation["owner"],"confirmedAt":confirmed});
            ensure!(prior["tracking"].is_null() || prior["tracking"] == record, "R22 merge conflict");
            let k = key(&prior["proposal"]);
            self.db().execute("INSERT OR IGNORE INTO gov_tracking VALUES (?,?,?,?,?)",
                params![k,work,scope,class,canonical_json(&record)])?;
            self.deadline(&k,&record,now)?;
            crate::autonomy::track(&self.auth,order,&record)?;
            Ok(record)
        })
    }

    pub(crate) fn expire(&self, proposal: &Value, now: u64) -> Result<()> {
        let item = self.get(proposal)?;
        ensure!(item["tracking"].is_object(), "R22 unknown merge");
        self.deadline(&key(proposal), &item["tracking"], now)?;
        Ok(())
    }

    fn observations(&self, k: &str) -> Result<Vec<Value>> {
        self.rows(
            "SELECT id,record FROM gov_observations WHERE k=? ORDER BY rowid",
            [k],
            |row| {
                let mut record = decode(row, 1)?;
                record["id"] = row.get::<_, String>(0)?.into();
                Ok(record)
            },
        )
    }

    fn store_observation(&self, k: &str, record: &Value) -> Result<String> {
        let id = digest(record);
        self.db().execute(
            "INSERT INTO gov_observations VALUES (?,?,?)",
            params![id, k, canonical_json(record)],
        )?;
        Ok(id)
    }

    fn deadline(&self, k: &str, track: &Value, now: u64) -> Result<Vec<Value>> {
        let mut reports = self.observations(k)?;
        if !time(now)
            || now < number(&track["deadline"])
            || reports
                .iter()
                .any(|r| r["evaluated"] == true || r["type"] == "DEADLINE")
        {
            return Ok(reports);
        }
        let mut record = track.clone();
        record["type"] = "DEADLINE".into();
        record["recordedAt"] = now.into();
        record["evaluated"] = false.into();
        record["action"] = "NO_EXPANSION".into();
        record["id"] = if self.db().is_readonly("main")? {
            digest(&record).into()
        } else {
            self.store_observation(k, &record)?.into()
        };
        reports.push(record);
        Ok(reports)
    }

    pub fn observe(&self, order: &Value, observation: &Value, now: u64) -> Result<Value> {
        self.record_observation(order, observation, now, false)
    }

    pub(crate) fn observe_delegated(
        &self,
        order: &Value,
        observation: &Value,
        now: u64,
    ) -> Result<Value> {
        self.record_observation(order, observation, now, true)
    }

    fn record_observation(
        &self,
        order: &Value,
        observation: &Value,
        now: u64,
        delegated: bool,
    ) -> Result<Value> {
        self.auth.ledger.atomic(|| {
            let prior = self.accepted(order)?;
            ensure!(
                prior["decision"].get("delegation").is_some() == delegated,
                "SIGNED_OBSERVATION_REQUIRED"
            );
            let track = &prior["tracking"];
            ensure!(
                !track.is_null()
                    && track["merge"] == observation["merge"]
                    && track["scope"] == self.auth.scope(),
                "R22 unknown merge"
            );
            let k = key(&prior["proposal"]);
            let reports = self.deadline(&k, track, now)?;
            if let Some(old) = reports
                .iter()
                .find(|r| r["type"] == "REPORT" && r["observation"] == *observation)
            {
                return Ok(json!({"id":old["id"],"action":old["action"]}));
            }
            let received = time(now).then_some(now);
            let rolled_back = reports.iter().any(|r| number(&r["recordedAt"]) > now);
            let timing = if rolled_back {
                Value::Null
            } else {
                json!(received)
            };
            let mut result = call(
                "observationResult",
                &[track.clone(), observation.clone(), timing],
            )?;
            result
                .as_object_mut()
                .context("R22")?
                .extend(track.as_object().context("R22")?.clone());
            result["type"] = "REPORT".into();
            result["observation"] = observation.clone();
            result["recordedAt"] = json!(received);
            result["needsDetails"] =
                (observation["missed"] == true && !diagnosed(observation)).into();
            let id = self.store_observation(&k, &result)?;
            if result["action"] == "SUSPENDED" {
                self.auth.stop("SUSPENDED", "R12", &json!(key_of(order)))?;
            }
            Ok(json!({"id":id,"action":result["action"]}))
        })
    }

    pub fn expansion(
        &self,
        scope: &str,
        change_class: &str,
        allow: &Value,
        now: u64,
    ) -> Result<Value> {
        let allow = array(allow);
        ensure!(
            !scope.trim().is_empty()
                && !change_class.trim().is_empty()
                && !allow.is_empty()
                && allow.iter().all(text),
            "R22 invalid scope"
        );
        self.auth.ledger.atomic(|| {
            let tracked = self.rows(
                "SELECT k,record FROM gov_tracking WHERE scope=? AND class=? ORDER BY rowid",
                [scope, change_class],
                |row| Ok((row.get::<_, String>(0)?, decode(row, 1)?)),
            )?;
            let mut holds = Vec::new();
            for (k, track) in tracked {
                let reports = self.deadline(&k, &track, now)?;
                let reason = match observed_outcome(&reports) {
                    Some("SUSPENDED") => "MISSED",
                    Some("REVIEW") => "CONFLICT",
                    Some("NO_EXPANSION") => "OVERDUE",
                    _ if !time(now)
                        || !positive(&track["confirmedAt"])
                        || now < number(&track["confirmedAt"])
                        || reports.iter().any(|r| number(&r["recordedAt"]) > now) =>
                    {
                        "CLOCK"
                    }
                    Some(_) => continue,
                    None => "UNOBSERVED",
                };
                let records: Vec<_> = reports.iter().map(|r| &r["id"]).collect();
                let added: Vec<_> = allow
                    .iter()
                    .filter(|f| !array(&track["allow"]).contains(f))
                    .collect();
                holds.push(
                    json!({"work":track["work"], "deadline":track["deadline"],"reason":reason,
                    "records": records,"added":added}),
                );
            }
            let held = holds.iter().any(|h| !array(&h["added"]).is_empty());
            Ok(json!({"decision": if held {"HELD"} else {"REVIEW"}, "holds":holds}))
        })
    }

    pub fn evaluate_config(&self, target: &Value, baseline: &Value, runs: &Value) -> Result<Value> {
        ensure!(
            fields(target, &["scope", "config", "issuer"]) && positive(&target["generation"]),
            "R30 invalid target"
        );
        ensure!(runs.is_array(), "R20 invalid runs");
        self.auth.ledger.atomic(|| {
            self.ready()?;
            let id = canonical_json(&json!([
                target["scope"],
                target["config"],
                target["generation"]
            ]));
            let plan = json!({"target":target,"baseline":baseline});
            let read_only = self.db().is_readonly("main")?;
            if read_only {
                ensure!(array(runs).is_empty(), "READ_ONLY");
            } else {
                self.db().execute(
                    "INSERT OR IGNORE INTO gov_config VALUES (?,?)",
                    params![id, canonical_json(&plan)],
                )?;
            }
            ensure!(
                self.one("SELECT baseline FROM gov_config WHERE target=?", &id)? == plan,
                "R20 comparison changed"
            );
            let mut stmt = self
                .db()
                .prepare("INSERT OR IGNORE INTO gov_runs VALUES (?,?)")?;
            for run in array(runs) {
                stmt.execute(params![id, canonical_json(run)])?;
            }
            let records: Value = self
                .rows(
                    "SELECT record FROM gov_runs WHERE target=? ORDER BY record",
                    [&id],
                    |row| decode(row, 0),
                )?
                .into();
            let mut result = call(
                "compareRuns",
                &[target.clone(), baseline.clone(), records.clone()],
            )?;
            let receipt = digest(&json!([target, baseline, records, result]));
            let saved = json!({"records":records,"result":result});
            if !read_only {
                self.db().execute(
                    "INSERT OR IGNORE INTO gov_results VALUES (?,?,?)",
                    params![id, receipt, canonical_json(&saved)],
                )?;
            }
            result["receipt"] = receipt.into();
            Ok(result)
        })
    }

    pub fn assessment(&self, receipt: &str) -> Result<Value> {
        let results = self.rows(
            "SELECT c.baseline,r.record,(SELECT count(*) FROM gov_runs WHERE target=r.target)
             FROM gov_results r JOIN gov_config c ON c.target=r.target WHERE r.ref=?",
            [receipt],
            |row| Ok((decode(row, 0)?, decode(row, 1)?, row.get::<_, usize>(2)?)),
        )?;
        let Some((mut plan, result, count)) = results.into_iter().next() else {
            return Ok(Value::Null);
        };
        ensure!(
            digest(&json!([
                plan["target"],
                plan["baseline"],
                result["records"],
                result["result"]
            ])) == receipt,
            "R30 invalid receipt"
        );
        plan["current"] = (array(&result["records"]).len() == count).into();
        plan["records"] = result["records"].clone();
        plan["result"] = result["result"].clone();
        Ok(plan)
    }

    pub fn improvement(&self, change: &Value) -> Result<Value> {
        self.one(
            "SELECT record FROM gov_improvements WHERE k=?",
            &key(change),
        )
    }

    pub fn improve(&self, change: &Value) -> Result<Value> {
        ensure!(
            versioned(change)
                && fields(change, &["cause", "scope", "reason", "event", "proposal"])
                && positive(&change["checkedAt"])
                && matches!(
                    change["method"].as_str(),
                    Some("ADD" | "CHANGE" | "COMBINE" | "DEFER" | "RETIRE")
                ),
            "R29 invalid proposal"
        );
        self.auth.ledger.atomic(|| {
            let prior = self.improvement(change)?;
            if !prior.is_null() {
                return Ok(if prior["change"] == *change {
                    prior["decision"].clone()
                } else {
                    "CONFLICT".into()
                });
            }
            let event = change["event"].as_str().context("R29")?;
            let incident = self.one("SELECT record FROM gov_observations WHERE id=?", event)?;
            if incident.is_null() || incident["scope"] != change["scope"] {
                return Ok("HELD".into());
            }
            let compared = self.assessment(change["assessment"].as_str().unwrap_or_default())?;
            let comparison =
                if compared["target"]["scope"] == change["scope"] && compared["current"] == true {
                    compared["result"]["decision"].clone()
                } else {
                    Value::Null
                };
            let mut evidence = HashSet::new();
            let replayed = ["failure", "normal", "excluded"].iter().all(|&kind| {
                let c = &change["replay"][kind];
                c["result"] == "PASS" && text(&c["evidence"]) && evidence.insert(&c["evidence"])
            });
            let approval = &change["approval"];
            let approved = change["method"] != "DEFER"
                && text(&approval["owner"])
                && positive(&approval["at"])
                && number(&approval["at"]) >= number(&change["checkedAt"])
                && number(&change["checkedAt"]) >= number(&incident["recordedAt"])
                && (incident["needsDetails"] != true || diagnosed(&change["details"]));
            let coverage = &change["coverage"];
            let preserves = call("assessCoverage", std::slice::from_ref(coverage))? == "PASS"
                && array(&coverage["pastMisses"]).contains(&change["event"]);
            let decision = call(
                "reviewChange",
                &[json!({"approved":approved, "replayed":replayed,
                "preservesCoverage":preserves, "comparison":comparison})],
            )?;
            let record = json!({"change":change,"decision":decision});
            self.db().execute(
                "INSERT INTO gov_improvements VALUES (?,?)",
                params![key(change), canonical_json(&record)],
            )?;
            Ok(decision)
        })
    }

    pub fn accepts_coverage(&self, scope: &str, coverage: &Value, receipt: &str) -> Result<bool> {
        if call("assessCoverage", std::slice::from_ref(coverage))? != "PASS" {
            return Ok(false);
        }
        let missed = self.rows(
            "SELECT o.id FROM gov_observations o JOIN gov_tracking t ON t.k=o.k
             WHERE t.scope=? AND json_extract(o.record,'$.action')='SUSPENDED'",
            [scope],
            |row| Ok(Value::from(row.get::<_, String>(0)?)),
        )?;
        if missed.is_empty() {
            return Ok(true);
        }
        if self.assessment(receipt)?["current"] != true {
            return Ok(false);
        }
        let approved = self.rows("SELECT record FROM gov_improvements", [], |row| {
            decode(row, 0)
        })?;
        Ok(missed.iter().all(|id| {
            array(&coverage["pastMisses"]).contains(id)
                && approved.iter().any(|r| {
                    let change = &r["change"];
                    r["decision"] == "REQUALIFYING"
                        && change["assessment"] == receipt
                        && change["scope"] == scope
                        && change["coverage"] == *coverage
                        && change["event"] == *id
                })
        }))
    }
}

pub(crate) fn prepare_proposal(gov: &Governance<'_>, order: &Value, now: u64) -> Result<Value> {
    ensure!(time(now), "R25 invalid time");
    let id = format!(
        "ticket-{}-{}",
        order["repo"],
        order["workId"].as_str().context("R25")?
    );
    let hypothesis =
        "次ページの有無を判定すれば、前ページの操作を保ったまま最終ページでの空の遷移を防げる";
    let audience = "一覧を閲覧する利用者";
    let plan = json!({"hypothesis":hypothesis,"baseline":"現行の次へ操作","alternative":"最終ページで次へを無効化",
        "refutation":"空の遷移が残る、または手前のページで進めない","metric":"navigation-errors-v1",
        "unit":"failures","population":audience,"completed":2,"repeats":1,"reference":1,
        "tolerance":0,"budget":1,"stop":"指定した2ケースの完了または予算到達"});
    let plan_digest = gov.plan_experiment(&json!({"id":id,"version":1}), &plan)?;
    let replay: Vec<_> = (1..=2)
        .map(|page| {
            json!({"page":page,"total":2,"expected":(1..=2).contains(&(page+1)),
        "before":page<=2,"alternative":page<2})
        })
        .collect();
    let sensitive = replay.iter().any(|p| p["before"] != p["expected"])
        && replay.iter().any(|p| p["before"] == p["expected"]);
    let regression = replay
        .iter()
        .any(|p| p["before"] == p["expected"] && p["alternative"] != p["expected"]);
    let failures = replay
        .iter()
        .filter(|p| p["alternative"] != p["expected"])
        .count();
    let owner = "demo-maintainer";
    let goal = |name: &str, kind: &str, parent: &str| {
        json!({"id":name,"kind":kind,"parents":[parent],
        "version":1,"audience":audience,"owner":owner,"metric":"空の次ページへの遷移数","unit":"回",
        "denominator":"承認済みの2操作","baseline":"1回","target":"0回","guard":"手前では遷移可能","period":"適用後1日"})
    };
    Ok(
        json!({"id":id,"version":1,"source":order["workId"],"obtainedAt":now,"audience":audience,
        "hypothesis":hypothesis,"reason":order["problem"],"reconsider":"画面遷移の仕様を変更した時",
        "roots":["navigation"], "dependencies":[
            {"id":"usability","version":1,"kind":"principle","parents":[],"audience":audience,"owner":owner,
             "scope":"ページ送り","prohibitions":"許可外の機能変更","priority":1,"choice":"遷移できる操作だけ有効化",
             "prohibited":false,"reconsider":"対象画面が変わった時"},
            goal("listing","goal","usability"), goal("navigation","subgoal","listing")],
        "runs":[{"round":1,"planDigest":plan_digest,"cost":1,"evidence":"demo-replay-1","completed":replay.len(),
            "replay":replay,"sensitive":sensitive,"metric":plan["metric"],"failures":failures,"regression":regression}],
        "observation":{"owner":owner,"method":"2ページの一覧で先頭と最終ページを確認","deadline":now+86400}}),
    )
}

pub fn seed_proposal(gov: &Governance<'_>, order: &Value, now: u64) -> Result<()> {
    gov.auth.ledger.atomic(|| {
        let p = prepare_proposal(gov,order,now)?;
        ensure!(gov.submit(&p)? != "CONFLICT" && gov.decide(&json!({"id":p["id"],"version":p["version"],
            "owner":"demo-maintainer","at":now,"decision":"ACCEPT","reason":"例題の再現記録と対照を確認",
            "order":order}))? == "REFER_TO_R01", "R25");
        Ok(())
    })
}
