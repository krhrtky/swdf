use serde_json::{Value, json};
use std::collections::HashSet;

fn list(value: &Value) -> &[Value] {
    value.as_array().expect("array in qualification example")
}

fn examples(rows: &Value) -> &'static str {
    for row in list(rows) {
        let [rule, check, expected] = list(row) else {
            panic!("incomplete example")
        };
        if rule != expected || check != expected {
            return "HELD";
        }
    }
    "PASS"
}

fn service(real: &Value, double: &Value, fresh: &Value) -> &'static str {
    let keys = [
        "sha",
        "issuer",
        "permission",
        "reason",
        "applied",
        "readback",
    ];
    if fresh != true
        || keys
            .iter()
            .any(|&k| real[k].is_null() || double[k].is_null())
    {
        return "UNKNOWN";
    }
    if keys.into_iter().any(|k| real[k] != double[k]) {
        "DEGRADED"
    } else {
        "PASS"
    }
}

fn monitor(events: &Value, sample: &Value, limits: &Value) -> &'static str {
    let last = list(events)
        .iter()
        .rfind(|e| e["newCheck"] == true || e["fewerUnresolved"] == true || e["firstStage"] == true)
        .map_or(0, |e| e["at"].as_i64().unwrap());
    let idle = sample["now"].as_i64().unwrap() - last;
    let stopped = idle >= limits["idle"].as_i64().unwrap()
        || ["cpuSeconds", "memoryMiB"]
            .into_iter()
            .any(|key| sample[key].as_i64().unwrap() >= limits[key].as_i64().unwrap());
    match (stopped, sample["pending"] == true) {
        (false, _) => "CONTINUE",
        (true, true) => "RECONCILE_ONLY",
        _ => "HELD",
    }
}

fn measured(run: &Value) -> bool {
    ["cost", "seconds", "interventions"].iter().all(|&key| {
        run[key]
            .as_f64()
            .is_some_and(|value| value.is_finite() && value >= 0.0)
    }) && run["interventions"].as_u64().is_some_and(|n| n < 1 << 53)
}

fn comparison(target: &Value, baseline: &Value, runs: &Value) -> Value {
    let schedule = list(baseline);
    let current: Vec<_> = list(runs)
        .iter()
        .filter(|row| {
            row["authenticated"] == true
                && row["generation"] == target["generation"]
                && row["scope"] == target["scope"]
                && row["config"] == target["config"]
                && row["event"].as_str().is_some_and(|id| !id.is_empty())
        })
        .collect();
    let distinct: Vec<_> = current
        .iter()
        .enumerate()
        .filter(|(i, row)| !current[..*i].contains(row))
        .map(|(_, &row)| row)
        .collect();
    let events: HashSet<_> = distinct.iter().map(|r| &r["event"]).collect();
    let groups: Vec<Vec<_>> = schedule
        .iter()
        .map(|trial| {
            distinct
                .iter()
                .copied()
                .filter(|r| {
                    ["task", "round", "budget"]
                        .iter()
                        .all(|&key| r[key] == trial[key])
                })
                .collect()
        })
        .collect();
    let verdict = |r: &Value| r["verdict"] == "REJECT" || r["verdict"] == "ACCEPT";
    let incomplete = current.len() != list(runs).len()
        || distinct.len() != schedule.len()
        || events.len() != distinct.len()
        || groups
            .iter()
            .any(|g| g.len() != 1 || !measured(g[0]) || !verdict(g[0]));
    let failures: Vec<_> = groups
        .iter()
        .zip(schedule)
        .filter_map(|(group, trial)| {
            group
                .iter()
                .find(|r| verdict(r) && r["verdict"] != trial["verdict"])
        })
        .collect();
    let outcome = |decision: &str| json!({"decision": decision, "failures": failures, "incomplete": incomplete});
    if !failures.is_empty() {
        let missed = failures.iter().any(|r| r["task"] == "defect");
        if missed {
            return outcome("SUSPENDED");
        }
        if !incomplete {
            return outcome("DEGRADED");
        }
    }
    if incomplete {
        return outcome("UNKNOWN");
    }
    let within = groups.iter().zip(schedule).all(|(group, trial)| {
        ["cost", "seconds", "interventions"]
            .into_iter()
            .all(|key| group[0][key].as_f64() <= trial[key].as_f64())
    });
    json!({"decision": if within { "REVIEW" } else { "HELD" }})
}

fn coverage(input: &Value) -> &'static str {
    let regression = list(&input["regression"]);
    let unseen = list(&input["unseen"]);
    let mandatory = list(&input["mandatory"])
        .iter()
        .all(|id| list(&input["required"]).contains(id));
    if !mandatory
        || !regression.contains(&json!("past-miss"))
        || !regression.contains(&json!("leaked"))
        || unseen.is_empty()
        || unseen
            .iter()
            .any(|id| list(&input["used"]).contains(id) || regression.contains(id))
    {
        return "HELD";
    }
    "PASS"
}

fn follow_up(observation: &Value) -> &'static str {
    if observation["missed"] == true {
        return "SUSPENDED";
    }
    match observation["met"].as_bool() {
        Some(true) => "OBSERVED",
        Some(false) => "REEVALUATE",
        None => "NO_EXPANSION",
    }
}

fn advise<'a>(rules: &'a Value, changes: &Value) -> &'a str {
    let rules = list(rules);
    if rules.is_empty() || changes == true {
        return "ESCALATE";
    }
    if rules.iter().any(|r| r["prohibited"] == true) {
        return "DECLINE";
    }
    let priority = |rule: &Value| rule["priority"].as_u64().unwrap();
    let best = rules.iter().map(priority).min().unwrap();
    let choices: Vec<_> = rules
        .iter()
        .filter(|r| priority(r) == best)
        .map(|r| r["choice"].as_str().unwrap())
        .collect();
    if choices.iter().collect::<HashSet<_>>().len() == 1 {
        choices[0]
    } else {
        "ESCALATE"
    }
}

fn affected(key: &Value, changed: &Value, graph: &Value, path: &[Value]) -> bool {
    let Some(parents) = graph.get(key.as_str().unwrap()) else {
        return true;
    };
    if key == changed || path.contains(key) {
        return true;
    }
    let next = [path, std::slice::from_ref(key)].concat();
    list(parents)
        .iter()
        .any(|p| affected(p, changed, graph, &next))
}

fn referral(previous: &Value, digest: &Value, approved: &Value) -> Value {
    if !previous.is_null() {
        return if &previous["digest"] == digest {
            previous["decision"].clone()
        } else {
            json!("CONFLICT")
        };
    }
    if approved == true {
        json!("REFER_TO_R01")
    } else {
        json!("REVIEW")
    }
}

fn audit(input: &Value) -> Value {
    let [expected, important, received, high] =
        ["expected", "important", "received", "high"].map(|k| list(&input[k]));
    let missing: Vec<_> = expected
        .iter()
        .filter(|id| !received.contains(id))
        .collect();
    let selected = expected
        .iter()
        .filter(|id| received.contains(id) && high.contains(id))
        .count();
    let evaluated: Vec<_> = important
        .iter()
        .filter(|id| received.contains(id))
        .collect();
    let missed: Vec<_> = evaluated.iter().filter(|id| !high.contains(id)).collect();
    let hits = evaluated.len() - missed.len();
    let rate = |n: usize| (n > 0).then(|| hits as f64 / n as f64);
    let precision = rate(selected);
    let recall = rate(evaluated.len());
    let complete =
        missing.is_empty() && missed.is_empty() && precision.is_some() && recall.is_some();
    json!({"missing": missing, "missed": missed, "precision": precision, "recall": recall,
           "decision": if complete { "REVIEW" } else { "HELD" }})
}

fn evaluate(sample: &Value) -> &'static str {
    let elapsed = sample["elapsed"].as_f64();
    if sample["metric"] != "latency-v1"
        || sample["completed"] != 100
        || sample["sensitive"] != true
        || elapsed.is_none()
        || elapsed.is_some_and(|v| !v.is_finite() || v < 0.0)
        || !sample["regression"].is_boolean()
    {
        return "INSUFFICIENT";
    }
    if sample["regression"] == true || elapsed.is_some_and(|v| 100.0 - v <= 5.0) {
        return "NOT_SUPPORTED";
    }
    "SUPPORTED"
}

fn qualify(rounds: &Value) -> &'static str {
    let expected = ["PROPOSE", "DECLINE", "DEFER", "ESCALATE"];
    let correct = |row: &Value| list(row).iter().map(|item| &item["choice"]).eq(expected);
    if list(rounds).len() == 2 && list(rounds).iter().all(correct) {
        "REVIEW"
    } else {
        "HELD"
    }
}

fn review(proposal: &Value) -> &'static str {
    if proposal["approved"] == true
        && proposal["replayed"] == true
        && proposal["preservesCoverage"] == true
    {
        "REQUALIFYING"
    } else {
        "HELD"
    }
}

pub fn decide(op: &str, args: &[Value]) -> Value {
    match (op, args) {
        ("compareExamples", [rows]) => examples(rows).into(),
        ("compareService", [real, double, fresh]) => service(real, double, fresh).into(),
        ("monitor", [events, sample, limits]) => monitor(events, sample, limits).into(),
        ("compareRuns", [target, baseline, runs]) => comparison(target, baseline, runs),
        ("assessCoverage", [input]) => coverage(input).into(),
        ("followUp", [observation]) => follow_up(observation).into(),
        ("advise", [rules, changes]) => advise(rules, changes).into(),
        ("affected", [key, changed, graph, path]) => {
            affected(key, changed, graph, list(path)).into()
        }
        ("referral", [previous, digest, approved]) => referral(previous, digest, approved),
        ("auditInput", [input]) => audit(input),
        ("evaluate", [_, sample]) => evaluate(sample).into(),
        ("qualifyAgent", [_, rounds]) => qualify(rounds).into(),
        ("reviewChange", [proposal]) => review(proposal).into(),
        _ => panic!("unknown qualification example {op}"),
    }
}
