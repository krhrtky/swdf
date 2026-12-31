use crate::{digest, valid};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

type Check = Result<(), &'static str>;

fn rows(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn id(row: &Value) -> &str {
    row["id"].as_str().unwrap_or_default()
}

fn names(values: &Value) -> impl Iterator<Item = &str> {
    rows(values).iter().filter_map(Value::as_str)
}

fn keys(object: &Value) -> impl Iterator<Item = &str> {
    object
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys().map(String::as_str))
}

fn exactly_once<'a>(
    expected: impl IntoIterator<Item = &'a str>,
    actual: impl IntoIterator<Item = &'a str>,
) -> bool {
    let mut pending = HashSet::new();
    expected.into_iter().all(|key| pending.insert(key))
        && actual.into_iter().all(|key| pending.remove(key))
        && pending.is_empty()
}

fn complete(plan: &Value, reports: &Value) -> bool {
    exactly_once(keys(plan), rows(reports).iter().map(id))
}

fn lookup(order: &Value, ledger: &Value) -> Value {
    if !valid("order", order) {
        return json!("INVALID_ORDER");
    }
    let previous = rows(ledger)
        .iter()
        .find(|row| row["repo"] == order["repo"] && row["workId"] == order["workId"]);
    match previous {
        None => json!("NEW"),
        Some(row) if row["orderDigest"] != digest(order) => json!("KEY_CONFLICT"),
        Some(row) => row["result"].clone(),
    }
}

fn policy_digest(plan: &Value) -> String {
    digest(&json!([
        plan["orderDigest"],
        plan["profileDigest"],
        plan["allow"],
        plan["app"],
        plan["tests"],
        plan["mutations"],
        plan["inputs"],
        plan["epoch"],
        plan["qualification"]
    ]))
}

fn binding(plan: &Value, candidate: &Value) -> String {
    digest(&json!([
        plan["orderDigest"],
        plan["policyDigest"],
        candidate["attempt"],
        candidate["head"],
        candidate["tree"]
    ]))
}

fn receipt_digest(proof: &Value) -> String {
    let mut reports = rows(&proof["reports"]).to_vec();
    for report in &mut reports {
        if let Some(cases) = report.get_mut("ran").and_then(Value::as_array_mut) {
            cases.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
    }
    reports.sort_by(|a, b| id(a).cmp(id(b)));
    let mut mutations: Vec<_> = rows(&proof["mutations"]).iter().collect();
    mutations.sort_by(|a, b| id(a).cmp(id(b)));
    digest(&json!([
        proof["binding"],
        reports,
        proof["positiveControl"],
        mutations
    ]))
}

fn seconds(row: &Value, field: &str) -> u64 {
    // The schema also admits exact integers written in exponent notation.
    row[field].as_f64().unwrap_or_default() as u64
}

fn valid_schedule(q: &Value) -> bool {
    if !valid("qualification", q) {
        return false;
    }
    let issued = seconds(q, "issuedAt");
    let expires = seconds(q, "expiresAt");
    let mut seen = HashSet::new();
    issued < expires
        && rows(&q["schedule"]).iter().all(|slot| {
            let start = seconds(slot, "start");
            let deadline = seconds(slot, "deadline");
            seen.insert(id(slot)) && issued <= start && start < deadline && deadline <= expires
        })
}

fn qualified(order: &Value, q: &Value, health: &Value) -> bool {
    if !valid("health", health) || !valid_schedule(q) {
        return false;
    }
    let now = seconds(health, "now");
    let monitor = seconds(health, "monitorAt");
    let issued = seconds(q, "issuedAt");
    if health["state"] != "HEALTHY"
        || health["trustedClock"] != true
        || health["evidenceAuthenticated"] != true
        || health["generation"] != q["generation"]
        || health["configDigest"] != q["configDigest"]
        || health["changeClass"] != q["changeClass"]
        || health["repo"] != order["repo"]
        || health["target"] != order["target"]
        || now < issued
        || now >= seconds(q, "expiresAt")
        || monitor < issued
        || monitor > now
        || now - monitor >= seconds(q, "maxGap")
    {
        return false;
    }
    let mut pending: HashMap<_, _> = rows(&q["schedule"])
        .iter()
        .map(|slot| (id(slot), slot))
        .collect();
    for run in rows(&health["runs"]) {
        let Some(slot) = pending.remove(id(run)) else {
            return false;
        };
        let completed = seconds(run, "completedAt");
        if run["authenticated"] != true
            || run["verdict"] != "PASS"
            || run["trigger"] != "SCHEDULED"
            || run["generation"] != q["generation"]
            || run["configDigest"] != q["configDigest"]
            || completed > now
            || completed < seconds(slot, "start")
            || completed >= seconds(slot, "deadline")
        {
            return false;
        }
    }
    pending.values().all(|slot| now < seconds(slot, "deadline"))
}

pub(crate) fn covered(order: &Value, plan: &Value) -> bool {
    let Some(mutations) = plan["mutations"].as_object() else {
        return false;
    };
    let tests = &plan["tests"];
    let criteria = rows(&order["criteria"]);
    let suites: Vec<_> = criteria
        .iter()
        .flat_map(|c| {
            let ac = id(c);
            [format!("public-{ac}"), format!("private-{ac}")]
        })
        .collect();
    let required = ["static", "regression", "runtime", "control"]
        .into_iter()
        .chain(suites.iter().map(String::as_str));
    let controls = ["red-before", "good-reference"]
        .into_iter()
        .chain(keys(&plan["mutations"]));
    if !exactly_once(required, keys(tests)) || !exactly_once(controls, names(&tests["control"])) {
        return false;
    }
    let mut witnessed = HashSet::new();
    for witness in mutations.values() {
        let suite = witness["suite"].as_str().unwrap_or_default();
        if !rows(&tests[suite]).contains(&witness["caseId"]) {
            return false;
        }
        if let Some((_, ac)) = suite.split_once('-') {
            witnessed.insert(ac);
        }
    }
    criteria.iter().all(|c| witnessed.contains(id(c)))
}

fn check_plan(order: &Value, plan: &Value, modified: &[Value]) -> Check {
    if !valid("order", order) || !valid("plan", plan) {
        return Err("FORMAT");
    }
    if plan["orderDigest"] != digest(order) {
        return Err("ORDER");
    }
    if !covered(order, plan) || !valid_schedule(&plan["qualification"]) {
        return Err("PLAN");
    }
    let files = rows(&order["files"]);
    if files.iter().any(|f| !rows(&plan["allow"]).contains(f))
        || modified.iter().any(|f| !files.contains(f))
    {
        return Err("SCOPE");
    }
    if plan["policyDigest"] != policy_digest(plan) {
        return Err("POLICY");
    }
    Ok(())
}

fn check_parent(order: &Value, candidate: &Value) -> Check {
    let parents = rows(&candidate["parents"]);
    if parents != std::slice::from_ref(&order["base"]) || candidate["head"] == order["base"] {
        return Err("PARENT");
    }
    Ok(())
}

fn check_evidence(snapshot: &Value, live: &Value) -> Check {
    let order = &snapshot["order"];
    let plan = &snapshot["plan"];
    let candidate = &snapshot["candidate"];
    let proof = &snapshot["proof"];
    check_plan(order, plan, rows(&candidate["modified"]))?;
    check_parent(order, candidate)?;
    if !valid("proof", proof) {
        return Err("FORMAT");
    }
    if proof["verified"] != true || proof["binding"] != binding(plan, candidate) {
        return Err("BINDING");
    }
    if !complete(&plan["tests"], &proof["reports"]) {
        return Err("REPORTS");
    }
    for report in rows(&proof["reports"]) {
        let planned = &plan["tests"][id(report)];
        if report["result"] != "PASS" || !exactly_once(names(planned), names(&report["ran"])) {
            return Err("RESULT");
        }
    }
    if proof["positiveControl"] != "PASS" || !complete(&plan["mutations"], &proof["mutations"]) {
        return Err("CAPABILITY");
    }
    for mutation in rows(&proof["mutations"]) {
        if mutation["outcome"] != "KILLED"
            || mutation["detectedBy"] != plan["mutations"][id(mutation)]
        {
            return Err("CAPABILITY");
        }
    }
    if live["receiptDigest"] != receipt_digest(proof) {
        return Err("RECEIPT");
    }
    if live["epoch"] != plan["epoch"] || live["inputs"] != plan["inputs"] {
        return Err("STALE");
    }
    Ok(())
}

fn gate(snapshot: &Value) -> Check {
    if !valid("root", snapshot) {
        return Err("FORMAT");
    }
    let order = &snapshot["order"];
    let plan = &snapshot["plan"];
    let candidate = &snapshot["candidate"];
    let live = &snapshot["live"];
    check_evidence(snapshot, live)?;
    if live["repo"] != order["repo"]
        || live["target"] != order["target"]
        || live["base"] != order["base"]
        || live["head"] != candidate["head"]
        || live["tree"] != candidate["tree"]
        || live["pr"] != candidate["pr"]
    {
        return Err("REF");
    }
    if !qualified(order, &plan["qualification"], &live["health"]) {
        return Err("QUALIFICATION");
    }
    if live["policyDigest"] != plan["policyDigest"]
        || live["app"] != plan["app"]
        || live["status"] != "success"
        || live["strict"] != true
        || live["protected"] != true
        || live["eligible"] != true
        || live["authorized"] != true
        || live["withinBudget"] != true
        || live["unspent"] != true
    {
        return Err("GUARD");
    }
    Ok(())
}

pub fn decide(op: &str, args: &[Value]) -> Result<Value, String> {
    let result = match (op, args) {
        ("gate", [snapshot]) => json!(gate(snapshot).err().unwrap_or("ALLOW_INTENT")),
        ("checkPlan", [order, plan]) => json!(check_plan(order, plan, &[]).err()),
        ("checkPlan", [order, plan, modified]) if modified.is_array() => {
            json!(check_plan(order, plan, rows(modified)).err())
        }
        ("checkParent", [order, candidate]) => json!(check_parent(order, candidate).err()),
        ("checkEvidence", [snapshot, live]) => json!(check_evidence(snapshot, live).err()),
        ("validSchedule", [q]) => json!(valid_schedule(q)),
        ("qualified", [order, q, health]) => json!(qualified(order, q, health)),
        ("lookup", [order, ledger]) if ledger.is_array() => lookup(order, ledger),
        ("policyDigest", [plan]) => json!(policy_digest(plan)),
        ("receiptDigest", [proof]) => json!(receipt_digest(proof)),
        ("binding", [plan, candidate]) => json!(binding(plan, candidate)),
        _ => return Err("GATE_ARGUMENTS".into()),
    };
    Ok(result)
}
