use crate::{digest, valid};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn list(v: &Value) -> &[Value] {
    v.as_array().unwrap()
}

fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}

fn names(v: &Value) -> impl Iterator<Item = &str> {
    list(v).iter().map(|name| name.as_str().unwrap())
}

fn keys(v: &Value) -> impl Iterator<Item = &str> {
    v.as_object().unwrap().keys().map(String::as_str)
}

fn same<'a>(left: impl Iterator<Item = &'a str>, right: impl Iterator<Item = &'a str>) -> bool {
    let mut left: Vec<_> = left.collect();
    let mut right: Vec<_> = right.collect();
    left.sort_unstable();
    right.sort_unstable();
    left == right && left.windows(2).all(|pair| pair[0] != pair[1])
}

pub(crate) fn receipt_digest(proof: &Value) -> String {
    let mut reports = list(&proof["reports"]).to_vec();
    for report in &mut reports {
        let mut cases: Vec<_> = names(&report["ran"]).collect();
        cases.sort_unstable();
        report["ran"] = json!(cases);
    }
    let mut mutations = list(&proof["mutations"]).to_vec();
    for entries in [&mut reports, &mut mutations] {
        entries.sort_by(|a, b| id(a).cmp(id(b)));
    }
    digest(&json!([
        proof["binding"],
        reports,
        proof["positiveControl"],
        mutations
    ]))
}

fn covered(criteria: &[Value], plan: &Value) -> bool {
    let controls = ["red-before", "good-reference"]
        .into_iter()
        .chain(keys(&plan["mutations"]));
    let witnesses = plan["mutations"].as_object().unwrap();
    same(names(&plan["tests"]["control"]), controls)
        && witnesses.values().all(|w| {
            let suite = w["suite"].as_str().unwrap();
            plan["tests"][suite]
                .as_array()
                .is_some_and(|cases| cases.contains(&w["caseId"]))
        })
        && criteria.iter().all(|criterion| {
            let suffix = format!("-{}", id(criterion));
            witnesses
                .values()
                .any(|w| w["suite"].as_str().unwrap().ends_with(&suffix))
        })
}

fn detects(plan: &Value, proof: &Value) -> bool {
    let mutations = list(&proof["mutations"]);
    proof["positiveControl"] == "PASS"
        && same(mutations.iter().map(id), keys(&plan["mutations"]))
        && mutations
            .iter()
            .all(|m| m["outcome"] == "KILLED" && m["detectedBy"] == plan["mutations"][id(m)])
}

fn planned(q: &Value) -> bool {
    let issued = q["issuedAt"].as_f64().unwrap();
    let expires = q["expiresAt"].as_f64().unwrap();
    let slots = list(&q["schedule"]);
    let ids: BTreeSet<_> = slots.iter().map(id).collect();
    issued < expires
        && ids.len() == slots.len()
        && slots.iter().all(|slot| {
            let start = slot["start"].as_f64().unwrap();
            let deadline = slot["deadline"].as_f64().unwrap();
            issued <= start && start < deadline && deadline <= expires
        })
}

fn qualified(order: &Value, q: &Value, health: &Value) -> bool {
    let now = health["now"].as_f64().unwrap();
    let monitor = health["monitorAt"].as_f64().unwrap();
    let issued = q["issuedAt"].as_f64().unwrap();
    let expires = q["expiresAt"].as_f64().unwrap();
    let gap = q["maxGap"].as_f64().unwrap();
    if health["state"] != "HEALTHY"
        || health["trustedClock"] != true
        || health["evidenceAuthenticated"] != true
    {
        return false;
    }
    if now < issued || now >= expires || health["generation"] != q["generation"] {
        return false;
    }
    if health["repo"] != order["repo"]
        || health["target"] != order["target"]
        || health["configDigest"] != q["configDigest"]
        || health["changeClass"] != q["changeClass"]
    {
        return false;
    }
    if monitor < issued || monitor > now || now - monitor >= gap {
        return false;
    }
    let runs = list(&health["runs"]);
    let slots = list(&q["schedule"]);
    let observed: BTreeMap<_, _> = runs.iter().map(|run| (id(run), run)).collect();
    if observed.len() != runs.len()
        || observed
            .keys()
            .any(|key| !slots.iter().any(|slot| id(slot) == *key))
    {
        return false;
    }
    slots.iter().all(|slot| {
        let deadline = slot["deadline"].as_f64().unwrap();
        let Some(run) = observed.get(id(slot)) else {
            return now < deadline;
        };
        let completed = run["completedAt"].as_f64().unwrap();
        run["authenticated"] == true
            && run["trigger"] == "SCHEDULED"
            && run["verdict"] == "PASS"
            && run["generation"] == q["generation"]
            && run["configDigest"] == q["configDigest"]
            && slot["start"].as_f64().unwrap() <= completed
            && completed < deadline
            && completed <= now
    })
}

fn lookup(order: &Value, ledger: &Value) -> Value {
    if !valid("order", order) {
        return json!("INVALID_ORDER");
    }
    let key = |v: &Value| v["repo"] == order["repo"] && v["workId"] == order["workId"];
    let Some(row) = list(ledger).iter().find(|r| key(r)) else {
        return json!("NEW");
    };
    if row["orderDigest"] != digest(order) {
        return json!("KEY_CONFLICT");
    }
    row["result"].clone()
}

fn gate(snapshot: &Value) -> &'static str {
    if !valid("root", snapshot) {
        return "FORMAT";
    }
    let order = &snapshot["order"];
    let plan = &snapshot["plan"];
    let candidate = &snapshot["candidate"];
    let proof = &snapshot["proof"];
    let live = &snapshot["live"];
    if plan["orderDigest"] != digest(order) {
        return "ORDER";
    }
    let criteria = list(&order["criteria"]);
    let expected: Vec<_> = ["static", "regression", "runtime", "control"]
        .into_iter()
        .map(String::from)
        .chain(
            criteria
                .iter()
                .flat_map(|ac| ["public", "private"].map(|kind| format!("{kind}-{}", id(ac)))),
        )
        .collect();
    if !same(keys(&plan["tests"]), expected.iter().map(String::as_str))
        || !covered(criteria, plan)
        || !planned(&plan["qualification"])
    {
        return "PLAN";
    }
    let subset = |a: &Value, b: &Value| list(a).iter().all(|v| list(b).contains(v));
    if !subset(&order["files"], &plan["allow"]) || !subset(&candidate["modified"], &order["files"])
    {
        return "SCOPE";
    }
    let policy = [
        "orderDigest",
        "profileDigest",
        "allow",
        "app",
        "tests",
        "mutations",
        "inputs",
        "epoch",
        "qualification",
    ]
    .map(|field| &plan[field]);
    if plan["policyDigest"] != digest(&json!(policy)) {
        return "POLICY";
    }
    if candidate["parents"] != json!([order["base"]]) || candidate["head"] == order["base"] {
        return "PARENT";
    }
    let binding = json!([
        plan["orderDigest"],
        plan["policyDigest"],
        candidate["attempt"],
        candidate["head"],
        candidate["tree"]
    ]);
    if proof["verified"] != true || proof["binding"] != digest(&binding) {
        return "BINDING";
    }
    let reports = list(&proof["reports"]);
    if !same(reports.iter().map(id), expected.iter().map(String::as_str)) {
        return "REPORTS";
    }
    if reports
        .iter()
        .any(|r| r["result"] != "PASS" || !same(names(&r["ran"]), names(&plan["tests"][id(r)])))
    {
        return "RESULT";
    }
    if !detects(plan, proof) {
        return "CAPABILITY";
    }
    if receipt_digest(proof) != live["receiptDigest"] {
        return "RECEIPT";
    }
    if live["epoch"] != plan["epoch"] || live["inputs"] != plan["inputs"] {
        return "STALE";
    }
    if ["repo", "target", "base"]
        .iter()
        .any(|k| live[k] != order[k])
        || live["pr"] != candidate["pr"]
        || live["head"] != candidate["head"]
        || live["tree"] != candidate["tree"]
    {
        return "REF";
    }
    if !qualified(order, &plan["qualification"], &live["health"]) {
        return "QUALIFICATION";
    }
    if live["policyDigest"] != plan["policyDigest"]
        || live["app"] != plan["app"]
        || live["status"] != "success"
        || [
            "strict",
            "protected",
            "eligible",
            "authorized",
            "withinBudget",
        ]
        .iter()
        .any(|k| live[k] != true)
        || live["unspent"] != true
    {
        return "GUARD";
    }
    "ALLOW_INTENT"
}

pub fn decide(op: &str, args: &[Value]) -> Value {
    match (op, args) {
        ("gate", [snapshot]) => json!(gate(snapshot)),
        ("lookup", [order, ledger]) => lookup(order, ledger),
        _ => panic!("unknown contract operation {op}"),
    }
}
