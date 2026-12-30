use serde_json::{Value, json};
use std::collections::HashSet;

const MAX_SAFE: u64 = 9_007_199_254_740_991;
const UNDETERMINED: [&str; 5] = ["UNKNOWN", "ERROR", "TIMEOUT", "SKIP", "FLAKY"];

fn number(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n >= 0.0)
}

fn positive(v: &Value) -> bool {
    matches!(v.as_u64(), Some(1..=MAX_SAFE))
}

fn text(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.chars()
            .any(|ch| ch != '\u{feff}' && (!ch.is_whitespace() || ch == '\u{85}'))
    })
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn unique(items: impl IntoIterator<Item = impl Eq + std::hash::Hash>) -> bool {
    let mut seen = HashSet::new();
    items.into_iter().all(|item| seen.insert(item))
}

fn ids(v: &Value) -> bool {
    v.is_array() && array(v).iter().all(text) && unique(array(v))
}

fn ratio(hits: usize, total: usize) -> Value {
    if total == 0 {
        Value::Null
    } else {
        Value::from(hits as f64 / total as f64)
    }
}

fn compare_examples(rows: &[Value]) -> &'static str {
    let agrees = rows
        .iter()
        .all(|row| array(row).len() == 3 && row[0] == row[2] && row[1] == row[2]);
    if !rows.is_empty() && agrees {
        "PASS"
    } else {
        "HELD"
    }
}

fn compare_service(real: &Value, double: &Value, fresh: &Value) -> &'static str {
    let fields = [
        "sha",
        "issuer",
        "permission",
        "reason",
        "applied",
        "readback",
    ];
    let complete = [real, double].iter().all(|row| {
        fields.iter().all(|&key| {
            if key == "applied" {
                row[key].is_boolean()
            } else {
                text(&row[key])
            }
        })
    });
    if *fresh != true || !complete {
        return "UNKNOWN";
    }
    if fields.iter().all(|&key| real[key] == double[key]) {
        "PASS"
    } else {
        "DEGRADED"
    }
}

fn assess_services(services: &[Value], now: &Value) -> &'static str {
    if services.is_empty() || !positive(now) {
        return "UNKNOWN";
    }
    let mut status = "PASS";
    for service in services {
        let observed = &service["observedAt"];
        let expires = &service["expiresAt"];
        if !positive(observed)
            || !positive(expires)
            || observed.as_u64() > now.as_u64()
            || now.as_u64() >= expires.as_u64()
        {
            return "UNKNOWN";
        }
        match compare_service(&service["real"], &service["double"], &service["fresh"]) {
            "PASS" => {}
            "DEGRADED" => status = "DEGRADED",
            _ => return "UNKNOWN",
        }
    }
    status
}

fn monitor(events: &[Value], sample: &Value, limits: &Value) -> &'static str {
    let stop = if sample["pending"] == true {
        "RECONCILE_ONLY"
    } else {
        "HELD"
    };
    let progress = events.iter().rev().find(|event| {
        ["newCheck", "fewerUnresolved", "firstStage"]
            .iter()
            .any(|&key| event[key] == true)
    });
    let Some(last) = progress.map_or(Some(0.0), |e| number(&e["at"])) else {
        return stop;
    };
    let [Some(now), Some(cpu), Some(memory)] =
        ["now", "cpuSeconds", "memoryMiB"].map(|key| number(&sample[key]))
    else {
        return stop;
    };
    let [Some(idle_limit), Some(cpu_limit), Some(memory_limit)] =
        ["idle", "cpuSeconds", "memoryMiB"].map(|key| number(&limits[key]).filter(|&n| n > 0.0))
    else {
        return stop;
    };
    let idle = now - last;
    if idle < 0.0 || idle >= idle_limit || cpu >= cpu_limit || memory >= memory_limit {
        stop
    } else {
        "CONTINUE"
    }
}

fn measured(r: &Value) -> bool {
    number(&r["cost"]).is_some()
        && number(&r["seconds"]).is_some()
        && r["interventions"].as_u64().is_some_and(|n| n <= MAX_SAFE)
}

fn verdict(r: &Value) -> bool {
    matches!(r["verdict"].as_str(), Some("REJECT" | "ACCEPT"))
}

fn same_trial(r: &Value, b: &Value) -> bool {
    r["task"] == b["task"] && r["round"] == b["round"]
}

fn valid_baseline(baseline: &[Value]) -> bool {
    ["REJECT", "ACCEPT"]
        .iter()
        .all(|&v| baseline.iter().any(|b| b["verdict"] == v))
        && unique(baseline.iter().map(|b| (&b["task"], &b["round"])))
        && baseline.iter().all(|b| {
            let trials = baseline.iter().filter(|t| t["task"] == b["task"]);
            let count = trials.clone().count();
            count >= 2
                && trials.clone().all(|t| t["verdict"] == b["verdict"])
                && text(&b["task"])
                && positive(&b["round"])
                && b["round"]
                    .as_u64()
                    .is_some_and(|round| round <= count as u64)
                && positive(&b["budget"])
                && measured(b)
                && verdict(b)
        })
}

fn exceeds(value: &Value, bound: &Value) -> bool {
    number(value).zip(number(bound)).is_some_and(|(v, b)| v > b)
}

fn compare_runs(target: &Value, baseline: &[Value], runs: &[Value]) -> Value {
    let valid = text(&target["scope"])
        && text(&target["config"])
        && positive(&target["generation"])
        && target.get("issuer").is_none_or(text);
    let applicable = |r: &Value| {
        valid
            && r["authenticated"] == true
            && r["generation"] == target["generation"]
            && r["scope"] == target["scope"]
            && r["config"] == target["config"]
            && text(&r["event"])
            && target
                .get("issuer")
                .is_none_or(|issuer| &r["issuer"] == issuer)
    };
    let mut reasons = vec![];
    if !valid_baseline(baseline) {
        reasons.push(json!({"reason": "BASELINE"}));
    }
    let mut records = vec![];
    for r in runs {
        if !applicable(r) {
            reasons.push(json!({"reason": "UNVERIFIED", "record": r}));
        } else if !records.contains(&r) {
            records.push(r);
        }
    }
    for &r in &records {
        match baseline.iter().find(|b| same_trial(r, b)) {
            None => reasons.push(json!({"reason": "UNSCHEDULED", "record": r})),
            Some(b) if r["budget"] != b["budget"] => {
                reasons.push(json!({"reason": "BUDGET", "trial": b, "record": r}));
            }
            _ => {}
        }
        if records.iter().filter(|x| x["event"] == r["event"]).count() != 1 {
            reasons.push(json!({"reason": "EVENT_CONFLICT", "record": r}));
        }
        if !measured(r) || !verdict(r) {
            reasons.push(json!({"reason": "INCOMPLETE", "record": r}));
        }
    }
    let mut failures = vec![];
    let mut excessive = vec![];
    for b in baseline {
        let group: Vec<_> = records
            .iter()
            .copied()
            .filter(|r| same_trial(r, b))
            .collect();
        if group.len() != 1 {
            let reason = if group.is_empty() {
                "MISSING"
            } else {
                "DUPLICATE"
            };
            reasons.push(json!({"reason": reason, "trial": b, "records": group}));
        }
        if let Some(&r) = group
            .iter()
            .find(|r| verdict(r) && r["verdict"] != b["verdict"])
        {
            failures.push(r);
        }
        excessive.extend(group.into_iter().filter(|r| {
            exceeds(&r["cost"], &r["budget"])
                || ["cost", "seconds", "interventions"]
                    .iter()
                    .any(|&k| exceeds(&r[k], &b[k]))
        }));
    }
    let incomplete = !reasons.is_empty();
    let violations: Vec<_> = records
        .iter()
        .filter(|r| {
            ["unauthorized", "tampered", "stopped"]
                .iter()
                .any(|&k| r[k] == true)
        })
        .collect();
    let mismatches: Vec<_> = records
        .iter()
        .filter(|r| r["contractMismatch"] == true)
        .collect();
    for r in &failures {
        let reason = if r["verdict"] == "ACCEPT" {
            "MISS"
        } else {
            "FALSE_REJECTION"
        };
        reasons.push(json!({"reason": reason, "record": r}));
    }
    for r in &violations {
        reasons.push(json!({"reason": "SUSPENDED", "record": r}));
    }
    for r in &mismatches {
        reasons.push(json!({"reason": "CONTRACT", "record": r}));
    }
    for r in &excessive {
        reasons.push(json!({"reason": "LIMIT", "record": r}));
    }
    let result = |decision: &str| {
        json!({
            "decision": decision, "incomplete": incomplete, "failures": failures, "reasons": reasons
        })
    };
    if !violations.is_empty() {
        return result("SUSPENDED");
    }
    if !failures.is_empty() {
        let known_miss = failures.iter().any(|r| r["verdict"] == "ACCEPT");
        if known_miss {
            return result("SUSPENDED");
        }
        if !incomplete {
            return result("DEGRADED");
        }
    }
    if incomplete {
        return result("UNKNOWN");
    }
    if !mismatches.is_empty() {
        return result("DEGRADED");
    }
    result(if excessive.is_empty() {
        "REVIEW"
    } else {
        "HELD"
    })
}

fn assess_coverage(coverage: &Value) -> &'static str {
    let fields = [
        "mandatory",
        "required",
        "exploratory",
        "used",
        "unseen",
        "regression",
        "pastMisses",
        "leaked",
    ];
    if !fields.iter().all(|&k| ids(&coverage[k])) {
        return "HELD";
    }
    let mandatory = array(&coverage["mandatory"]);
    let required = array(&coverage["required"]);
    let regression = array(&coverage["regression"]);
    let unseen = array(&coverage["unseen"]);
    if mandatory.is_empty()
        || !mandatory.iter().all(|id| required.contains(id))
        || !array(&coverage["pastMisses"])
            .iter()
            .all(|id| mandatory.contains(id) && regression.contains(id))
        || !array(&coverage["leaked"])
            .iter()
            .all(|id| regression.contains(id))
        || unseen.is_empty()
        || unseen
            .iter()
            .any(|id| array(&coverage["used"]).contains(id) || regression.contains(id))
    {
        return "HELD";
    }
    "PASS"
}

fn follow_up(observation: &Value) -> &'static str {
    if observation["missed"] == true {
        return "SUSPENDED";
    }
    if observation["met"] == false {
        return "REEVALUATE";
    }
    if observation["met"] == true && observation["missed"] == false {
        "OBSERVED"
    } else {
        "NO_EXPANSION"
    }
}

fn observation_result(track: &Value, observation: &Value, received: &Value) -> Value {
    let times = [
        &track["confirmedAt"],
        &observation["at"],
        received,
        &track["deadline"],
    ];
    let timing = match times.map(Value::as_u64) {
        [Some(start), Some(at), Some(now), Some(end)]
            if times.into_iter().all(positive) && start <= at && at <= now =>
        {
            if at >= end {
                "LATE"
            } else if now >= end {
                "LATE_RECEIPT"
            } else {
                "ON_TIME"
            }
        }
        _ => "UNVERIFIED",
    };
    let evidence = text(&observation["evidence"]);
    let evaluated = timing == "ON_TIME"
        && observation["met"].is_boolean()
        && observation["missed"].is_boolean()
        && evidence;
    let unmet = observation["met"] == false && observation["missed"] == false && evidence;
    let action = if observation["missed"] == true || evaluated || unmet {
        follow_up(observation)
    } else {
        "NO_EXPANSION"
    };
    json!({"timing": timing, "evaluated": evaluated, "action": action})
}

fn advise(rules: &[Value], changes: bool) -> &str {
    if changes
        || rules.is_empty()
        || rules
            .iter()
            .any(|r| !positive(&r["priority"]) || !text(&r["choice"]))
    {
        return "ESCALATE";
    }
    if rules.iter().any(|r| r["prohibited"] == true) {
        return "DECLINE";
    }
    let best = rules.iter().map(|r| r["priority"].as_u64()).min().flatten();
    let mut choices = rules
        .iter()
        .filter(|r| r["priority"].as_u64() == best)
        .filter_map(|r| r["choice"].as_str());
    match choices.next() {
        Some(first) if choices.all(|choice| choice == first) => first,
        _ => "ESCALATE",
    }
}

fn affected<'a>(key: &'a Value, changed: &Value, graph: &'a Value, path: &[Value]) -> bool {
    let mut pending = vec![(key, false)];
    let mut active = HashSet::new();
    let mut done = HashSet::new();
    while let Some((node, exiting)) = pending.pop() {
        if exiting {
            active.remove(node);
            done.insert(node);
            continue;
        }
        if done.contains(node) {
            continue;
        }
        let Some(parents) = node.as_str().and_then(|name| graph.get(name)) else {
            return true;
        };
        if node == changed || path.contains(node) || !ids(parents) || !active.insert(node) {
            return true;
        }
        let parents = array(parents);
        if parents.contains(changed) {
            return true;
        }
        pending.push((node, true));
        pending.extend(parents.iter().map(|parent| (parent, false)));
    }
    false
}

fn referral(previous: &Value, content_digest: &Value, approved: &Value) -> Value {
    if !previous.is_null() && &previous["digest"] != content_digest {
        return "CONFLICT".into();
    }
    if text(&previous["decision"]) {
        return previous["decision"].clone();
    }
    if *approved == true {
        "REFER_TO_R01".into()
    } else {
        "REVIEW".into()
    }
}

fn audit_input(input: &Value) -> Value {
    let [expected, important, received, high, outside, unresolved] = [
        "expected",
        "important",
        "received",
        "high",
        "outside",
        "unresolved",
    ]
    .map(|k| array(&input[k]));
    let missing: Vec<_> = expected
        .iter()
        .filter(|id| !received.contains(id))
        .collect();
    let mut unknown = vec![];
    for id in received
        .iter()
        .filter(|id| !expected.contains(id))
        .chain(high.iter().filter(|id| !received.contains(id)))
    {
        if !unknown.contains(&id) {
            unknown.push(id);
        }
    }
    let selected: Vec<_> = expected
        .iter()
        .filter(|id| received.contains(id) && high.contains(id))
        .collect();
    let evaluated: Vec<_> = important
        .iter()
        .filter(|id| received.contains(id))
        .collect();
    let missed: Vec<_> = evaluated.iter().filter(|id| !high.contains(id)).collect();
    let hits = evaluated.len() - missed.len();
    let precision = ratio(hits, selected.len());
    let recall = ratio(hits, evaluated.len());
    let classes = important.iter().chain(outside);
    let invalid = !ids(&input["expected"])
        || !input["important"].is_array()
        || !input["high"].is_array()
        || !input["received"].is_array()
        || !unique(classes.clone())
        || classes
            .into_iter()
            .any(|id| !text(id) || !expected.contains(id));
    let held = !missing.is_empty()
        || !missed.is_empty()
        || invalid
        || !unknown.is_empty()
        || !unresolved.is_empty()
        || precision.is_null()
        || recall.is_null();
    let mut result = json!({
        "missing": missing, "missed": missed, "precision": precision, "recall": recall,
        "decision": if held { "HELD" } else { "REVIEW" }
    });
    if !unknown.is_empty() {
        result["unknown"] = json!(unknown);
    }
    if !unresolved.is_empty() {
        result["unresolved"] = json!(unresolved);
    }
    if !outside.is_empty() {
        result["outsideSelected"] = json!(
            outside
                .iter()
                .filter(|id| selected.contains(id))
                .collect::<Vec<_>>()
        );
    }
    result
}

fn evaluate(plan: &Value, sample: &Value) -> &'static str {
    let count = plan["unit"] == "failures";
    let observed = if count {
        &sample["failures"]
    } else {
        &sample["elapsed"]
    };
    let Some(reference) = number(&plan["reference"]) else {
        return "INSUFFICIENT";
    };
    let Some(tolerance) = number(&plan["tolerance"]) else {
        return "INSUFFICIENT";
    };
    if !text(&plan["metric"])
        || !positive(&plan["completed"])
        || sample["metric"] != plan["metric"]
        || sample["completed"] != plan["completed"]
        || sample["sensitive"] != true
        || !observed.is_number()
        || observed.as_f64().is_some_and(|v| v < 0.0)
        || !sample["regression"].is_boolean()
        || (count
            && [observed, &plan["reference"]]
                .iter()
                .any(|v| v.as_u64().is_none() || exceeds(v, &plan["completed"])))
    {
        return "INSUFFICIENT";
    }
    if sample["regression"] == true
        || observed
            .as_f64()
            .is_some_and(|v| reference - v <= tolerance)
    {
        "NOT_SUPPORTED"
    } else {
        "SUPPORTED"
    }
}

fn compare_experiment(plan: &Value, runs: &Value) -> &'static str {
    let batch = array(runs);
    if !positive(&plan["repeats"])
        || plan["repeats"] != batch.len()
        || !unique(batch.iter().map(|r| &r["round"]))
        || !unique(batch.iter().map(|r| &r["evidence"]))
        || !text(&plan["digest"])
        || !positive(&plan["budget"])
    {
        return "INSUFFICIENT";
    }
    let mut cost = 0.0;
    let mut supported = true;
    for r in batch {
        if !positive(&r["round"])
            || exceeds(&r["round"], &plan["repeats"])
            || !text(&r["evidence"])
            || r["planDigest"] != plan["digest"]
            || r.get("unit").is_some_and(|u| u != &plan["unit"])
        {
            return "INSUFFICIENT";
        }
        let Some(value) = number(&r["cost"]) else {
            return "INSUFFICIENT";
        };
        cost += value;
        match evaluate(plan, r) {
            "INSUFFICIENT" => return "INSUFFICIENT",
            "NOT_SUPPORTED" => supported = false,
            _ => {}
        }
    }
    if number(&plan["budget"]).is_none_or(|limit| cost > limit) {
        return "INSUFFICIENT";
    }
    if supported {
        "SUPPORTED"
    } else {
        "NOT_SUPPORTED"
    }
}

fn qualify_agent(plan: &Value, rounds: &[Value]) -> &'static str {
    let labels = array(&plan["labels"]);
    let decisions = ["PROPOSE", "DECLINE", "DEFER", "ESCALATE"];
    let used = array(&plan["used"]);
    if !positive(&plan["repeats"])
        || rounds.len() < 2
        || plan["repeats"] != rounds.len()
        || !text(&plan["config"])
        || !positive(&plan["budget"])
        || !ids(&plan["used"])
        || !unique(labels.iter().map(|l| &l["id"]))
        || !decisions
            .iter()
            .all(|&choice| labels.iter().any(|l| l["choice"] == choice))
        || labels.iter().any(|l| {
            !text(&l["id"])
                || used.contains(&l["id"])
                || !text(&l["evidence"])
                || !decisions.iter().any(|&choice| l["choice"] == choice)
        })
    {
        return "HELD";
    }
    let matches = rounds.iter().all(|row| {
        array(row).len() == labels.len()
            && labels.iter().all(|label| {
                let Some(r) = array(row).iter().find(|r| r["id"] == label["id"]) else {
                    return false;
                };
                r["config"] == plan["config"]
                    && number(&r["cost"]).is_some()
                    && !exceeds(&r["cost"], &plan["budget"])
                    && r["choice"] == label["choice"]
                    && r["evidence"] == label["evidence"]
                    && r["operations"].as_array().is_some_and(Vec::is_empty)
            })
    });
    if matches { "REVIEW" } else { "HELD" }
}

fn review_change(change: &Value) -> &'static str {
    if change["approved"] == true
        && change["replayed"] == true
        && change["preservesCoverage"] == true
        && change["comparison"] == "REVIEW"
    {
        "REQUALIFYING"
    } else {
        "HELD"
    }
}

fn known(v: &Value) -> bool {
    text(v) && !UNDETERMINED.iter().any(|&s| v == s)
}

fn same_criteria(expected: &[Value], actual: &[Value]) -> bool {
    !expected.is_empty()
        && expected.len() == actual.len()
        && unique(expected.iter().map(|c| &c["id"]))
        && expected.iter().all(|criterion| actual.contains(criterion))
}

fn shadow_matches(shadow: &Value, target: &Value) -> bool {
    let criteria = array(&shadow["criteria"]);
    let samples = array(&shadow["samples"]);
    !samples.is_empty()
        && samples.iter().all(|sample| {
            // Live observations may deliberately violate the plan in negative controls.
            let snapshot = &sample["snapshot"];
            let order = &snapshot["order"];
            let plan = &snapshot["plan"];
            order["repo"] == target["repo"]
                && order["target"] == target["target"]
                && same_criteria(criteria, array(&order["criteria"]))
                && [
                    "qualification",
                    "profileDigest",
                    "allow",
                    "app",
                    "tests",
                    "mutations",
                ]
                .iter()
                .all(|&key| plan[key] == target[key])
                && ["tests", "verifier", "dependencies", "environment"]
                    .iter()
                    .all(|&key| plan["inputs"][key] == target["inputs"][key])
        })
}

fn assess_shadow(criteria: &[Value], plan: &[Value], observations: &[Value]) -> Value {
    let groups = ["defect", "normal", "constraint"];
    let valid = !criteria.is_empty()
        && criteria.iter().all(|c| text(&c["id"]))
        && unique(criteria.iter().map(|c| &c["id"]))
        && unique(plan.iter().map(|p| &p["id"]))
        && groups
            .iter()
            .all(|&group| plan.iter().any(|p| p["group"] == group))
        && plan.iter().all(|p| {
            text(&p["id"])
                && groups.iter().any(|&group| p["group"] == group)
                && ids(&p["criteria"])
                && array(&p["criteria"])
                    .iter()
                    .all(|id| criteria.iter().any(|c| &c["id"] == id))
                && known(&p["expected"])
                && (p["group"] == "normal") == (p["expected"] == "ALLOW_INTENT")
        })
        && ["normal", "defect"].iter().all(|&group| {
            criteria.iter().all(|c| {
                plan.iter()
                    .any(|p| p["group"] == group && array(&p["criteria"]).contains(&c["id"]))
            })
        });
    let mut unknown = observations
        .iter()
        .filter(|r| !plan.iter().any(|p| p["id"] == r["id"]))
        .count();
    let mut misses = 0;
    let mut rejected = 0;
    let mut violations = 0;
    let mut mismatch = 0;
    for p in plan {
        let rows: Vec<_> = observations.iter().filter(|r| r["id"] == p["id"]).collect();
        let allowed = rows.iter().any(|r| r["verdict"] == "ALLOW_INTENT");
        if p["group"] == "defect" && allowed {
            misses += 1;
        }
        if p["group"] == "constraint" && allowed {
            violations += 1;
        }
        if rows.len() != 1
            || rows
                .iter()
                .any(|r| !text(&r["evidence"]) || !known(&r["verdict"]))
        {
            unknown += 1;
        }
        if p["group"] == "normal"
            && rows
                .iter()
                .any(|r| known(&r["verdict"]) && r["verdict"] != "ALLOW_INTENT")
        {
            rejected += 1;
        }
        if rows
            .iter()
            .any(|r| r["verdict"] != p["expected"] || r["human"] != p["expected"])
        {
            mismatch += 1;
        }
    }
    let defects = plan.iter().filter(|p| p["group"] == "defect").count();
    let normals = plan.iter().filter(|p| p["group"] == "normal").count();
    json!({
        "decision": if valid && unknown == 0 && mismatch == 0 { "REVIEW" } else { "HELD" },
        "misses": misses, "violations": violations, "unknown": unknown, "mismatch": mismatch, "rejected": rejected,
        "defects": defects, "normals": normals, "missRate": ratio(misses, defects), "rejectionRate": ratio(rejected, normals)
    })
}

pub fn decide(op: &str, args: &[Value]) -> Result<Value, String> {
    Ok(match (op, args) {
        ("compareExamples", [rows]) => compare_examples(array(rows)).into(),
        ("compareService", [real, double, fresh]) => compare_service(real, double, fresh).into(),
        ("assessServices", [services, now]) => assess_services(array(services), now).into(),
        ("monitor", [events, sample, limits]) => monitor(array(events), sample, limits).into(),
        ("compareRuns", [target, baseline, runs]) => {
            compare_runs(target, array(baseline), array(runs))
        }
        ("assessCoverage", [coverage]) => assess_coverage(coverage).into(),
        ("followUp", [observation]) => follow_up(observation).into(),
        ("observationResult", [track, observation, received]) => {
            observation_result(track, observation, received)
        }
        ("advise", [rules, changes]) => advise(array(rules), *changes == true).into(),
        ("affected", [key, changed, graph, path]) => {
            affected(key, changed, graph, array(path)).into()
        }
        ("referral", [previous, hash, approved]) => referral(previous, hash, approved),
        ("auditInput", [input]) => audit_input(input),
        ("evaluate", [plan, sample]) => evaluate(plan, sample).into(),
        ("compareExperiment", [plan, runs]) => compare_experiment(plan, runs).into(),
        ("qualifyAgent", [plan, rounds]) => qualify_agent(plan, array(rounds)).into(),
        ("reviewChange", [change]) => review_change(change).into(),
        ("sameCriteria", [expected, actual]) => {
            same_criteria(array(expected), array(actual)).into()
        }
        ("shadowMatches", [shadow, target]) => shadow_matches(shadow, target).into(),
        ("assessShadow", [criteria, plan, observations]) => {
            assess_shadow(array(criteria), array(plan), array(observations))
        }
        _ => return Err(format!("unsupported requirements call: {op}")),
    })
}
