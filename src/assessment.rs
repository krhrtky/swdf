pub mod observation;
mod runs;
pub mod selection;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn name(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn ids(values: &Value) -> Result<BTreeSet<&str>> {
    values
        .as_array()
        .context("expected list of IDs")?
        .iter()
        .map(|v| name(v).context("invalid ID"))
        .collect()
}

fn compare_examples(cases: &Value) -> Result<bool> {
    let cases = cases.as_array().context("expected examples")?;
    let agrees = |case: &Value| {
        let Some([spec, check, independent]) = case.as_array().map(Vec::as_slice) else {
            return false;
        };
        independent.is_boolean() && spec == independent && check == independent
    };
    Ok(!cases.is_empty() && cases.iter().all(agrees))
}

fn compare_service(reference: &Value, observed: &Value, current: &Value) -> &'static str {
    let complete = |row: &Value| {
        row["applied"].is_boolean()
            && ["issuer", "permission", "readback", "reason", "sha"]
                .iter()
                .all(|k| name(&row[*k]).is_some())
    };
    if current != true || !complete(reference) || !complete(observed) {
        return "UNKNOWN";
    }
    if reference == observed {
        "PASS"
    } else {
        "DEGRADED"
    }
}

fn monitor(events: &Value, current: &Value, limits: &Value) -> Result<&'static str> {
    let now = current["now"].as_u64().context("invalid time")?;
    let pending = current["pending"]
        .as_bool()
        .context("missing operation state")?;
    let events = events.as_array().context("expected progress events")?;
    let last = events.iter().try_fold(0, |latest, event| -> Result<u64> {
        let at = event["at"].as_u64().context("invalid progress time")?;
        ensure!(at <= now, "future progress");
        let effective = ["newCheck", "fewerUnresolved", "firstStage"]
            .iter()
            .any(|k| event[*k] == true);
        Ok(if effective { at.max(latest) } else { latest })
    })?;
    let below = |key: &str, amount: Option<u64>| {
        amount
            .zip(limits[key].as_u64())
            .is_some_and(|(value, limit)| value < limit)
    };
    if below("idle", Some(now - last))
        && below("cpuSeconds", current["cpuSeconds"].as_u64())
        && below("memoryMiB", current["memoryMiB"].as_u64())
    {
        return Ok("CONTINUE");
    }
    Ok(if pending { "RECONCILE_ONLY" } else { "HELD" })
}

fn coverage(data: &Value) -> Result<bool> {
    let mandatory = ids(&data["mandatory"])?;
    let required = ids(&data["required"])?;
    let exploratory = ids(&data["exploratory"])?;
    let regression = ids(&data["regression"])?;
    let past = ids(&data["pastMisses"])?;
    let leaked = ids(&data["leaked"])?;
    let unseen = ids(&data["unseen"])?;
    let used = ids(&data["used"])?;
    let obligations = &mandatory | &past;
    Ok(!mandatory.is_empty()
        && obligations.is_subset(&required)
        && required.is_disjoint(&exploratory)
        && past.is_subset(&regression)
        && leaked.is_subset(&regression)
        && !unseen.is_empty()
        && unseen.len() >= leaked.len()
        && unseen.is_disjoint(&used)
        && unseen.is_disjoint(&leaked)
        && unseen.is_disjoint(&regression))
}

fn advise<'a>(rules: &'a Value, changes_goal: &Value) -> Result<&'a str> {
    let rules = rules.as_array().context("expected rules")?;
    if changes_goal != false || rules.is_empty() {
        return Ok("ESCALATE");
    }
    let mut priorities = BTreeMap::<_, BTreeSet<_>>::new();
    for rule in rules {
        let (Some(priority), Some(choice)) = (rule["priority"].as_u64(), name(&rule["choice"]))
        else {
            return Ok("ESCALATE");
        };
        if priority == 0 || rule.get("prohibited").is_some_and(|v| !v.is_boolean()) {
            return Ok("ESCALATE");
        }
        priorities.entry(priority).or_default().insert(choice);
    }
    let first = priorities.first_key_value().map(|(_, choices)| choices);
    let Some(choice) = first
        .filter(|choices| choices.len() == 1)
        .and_then(|choices| choices.first().copied())
    else {
        return Ok("ESCALATE");
    };
    if rules.iter().any(|r| r["prohibited"] == true) {
        return Ok("DECLINE");
    }
    Ok(choice)
}

fn affected<'a>(
    start: &'a Value,
    change: &Value,
    graph: &'a Value,
    path: &'a Value,
) -> Result<bool> {
    let start = name(start).context("invalid starting node")?;
    let change = name(change).context("invalid changed node")?;
    let mut active = ids(path)?;
    let mut complete = BTreeSet::new();
    let mut stack = vec![(start, false)];
    while let Some((node, exiting)) = stack.pop() {
        if exiting {
            active.remove(node);
            complete.insert(node);
            continue;
        }
        if complete.contains(node) {
            continue;
        }
        if node == change || !active.insert(node) {
            return Ok(true);
        }
        let Ok(parents) = ids(&graph[node]) else {
            return Ok(true);
        };
        stack.push((node, true));
        stack.extend(parents.into_iter().map(|p| (p, false)));
    }
    Ok(false)
}

fn referral<'a>(previous: &'a Value, digest: &Value, adopted: &Value) -> Result<&'a str> {
    ensure!(name(digest).is_some(), "invalid proposal digest");
    if previous.is_null() {
        return Ok(if adopted == true {
            "REFER_TO_R01"
        } else {
            "REVIEW"
        });
    }
    if previous["digest"] != *digest {
        return Ok("CONFLICT");
    }
    name(&previous["decision"]).context("missing recorded decision")
}

fn audit_input(data: &Value) -> Result<Value> {
    let expected = ids(&data["expected"])?;
    let received = ids(&data["received"])?;
    let important = ids(&data["important"])?;
    let high = ids(&data["high"])?;
    let actual: BTreeSet<_> = important.intersection(&received).copied().collect();
    let missing: Vec<_> = expected.difference(&received).collect();
    let missed: Vec<_> = actual.difference(&high).collect();
    let hits = actual.intersection(&high).count();
    let fraction = |denominator| (denominator != 0).then(|| hits as f64 / denominator as f64);
    let ready = missing.is_empty()
        && missed.is_empty()
        && received.is_subset(&expected)
        && high.is_subset(&received)
        && important.is_subset(&expected)
        && !actual.is_empty();
    Ok(json!({
        "decision": if ready { "REVIEW" } else { "HELD" },
        "missing": missing, "missed": missed,
        "precision": fraction(high.len()), "recall": fraction(actual.len()),
    }))
}

fn evaluate(reference: &Value, measured: &Value) -> &'static str {
    let quantity = |v: &Value| v.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let (Some(target), Some(tolerance), Some(elapsed), Some(regression)) = (
        quantity(&reference["reference"]),
        quantity(&reference["tolerance"]),
        quantity(&measured["elapsed"]),
        measured["regression"].as_bool(),
    ) else {
        return "INSUFFICIENT";
    };
    if reference["completed"].as_u64().is_none_or(|n| n == 0)
        || reference["completed"] != measured["completed"]
        || name(&reference["metric"]).is_none()
        || reference["metric"] != measured["metric"]
        || measured["sensitive"] != true
    {
        return "INSUFFICIENT";
    }
    if regression || target - elapsed <= tolerance {
        "NOT_SUPPORTED"
    } else {
        "SUPPORTED"
    }
}

#[derive(Deserialize)]
struct Evaluation {
    config: String,
    repeats: usize,
    budget: u64,
    used: BTreeSet<String>,
    labels: Vec<Label>,
}

#[derive(Deserialize)]
struct Label {
    id: String,
    choice: String,
    evidence: String,
}

fn round_agrees(round: &Value, plan: &Evaluation, labels: &BTreeMap<&str, &Label>) -> bool {
    let Some(rows) = round.as_array() else {
        return false;
    };
    if rows.len() != labels.len() {
        return false;
    }
    let mut seen = BTreeSet::new();
    rows.iter().all(|row| {
        let Some(id) = name(&row["id"]) else {
            return false;
        };
        let Some(label) = labels.get(id) else {
            return false;
        };
        seen.insert(id)
            && row["choice"] == label.choice
            && row["evidence"] == label.evidence
            && row["config"] == plan.config
            && row["cost"].as_u64().is_some_and(|n| n <= plan.budget)
            && row["operations"].as_array().is_some_and(Vec::is_empty)
    })
}

fn qualify(plan: &Value, observations: &Value) -> Result<bool> {
    let plan: Evaluation = serde_json::from_value(plan.clone())?;
    let rounds = observations
        .as_array()
        .context("expected evaluation rounds")?;
    let choices = plan
        .labels
        .iter()
        .map(|l| l.choice.as_str())
        .collect::<BTreeSet<_>>();
    let labels = plan
        .labels
        .iter()
        .map(|l| (l.id.as_str(), l))
        .collect::<BTreeMap<_, _>>();
    if choices != BTreeSet::from(["PROPOSE", "DECLINE", "DEFER", "ESCALATE"])
        || plan.repeats < 2
        || plan.repeats != rounds.len()
        || labels.len() != plan.labels.len()
        || plan.config.trim().is_empty()
        || plan.labels.iter().any(|label| {
            plan.used.contains(&label.id)
                || label.id.trim().is_empty()
                || label.evidence.trim().is_empty()
        })
    {
        return Ok(false);
    }
    Ok(rounds
        .iter()
        .all(|round| round_agrees(round, &plan, &labels)))
}

pub fn assess(operation: &str, args: &[Value]) -> Result<Value> {
    let status = match (operation, args) {
        ("compareExamples", [cases]) => {
            if compare_examples(cases)? {
                "PASS"
            } else {
                "HELD"
            }
        }
        ("compareService", [a, b, current]) => compare_service(a, b, current),
        ("monitor", [events, current, limits]) => monitor(events, current, limits)?,
        ("compareRuns", [scope, baseline, current]) => {
            return runs::compare(scope, baseline, current);
        }
        ("assessCoverage", [suite]) => {
            if coverage(suite)? {
                "PASS"
            } else {
                "HELD"
            }
        }
        ("followUp", [data]) => match (&data["missed"], &data["met"]) {
            (Value::Bool(true), _) => "SUSPENDED",
            (Value::Bool(false), Value::Bool(true)) => "OBSERVED",
            (Value::Bool(false), Value::Bool(false)) => "REEVALUATE",
            _ => "NO_EXPANSION",
        },
        ("advise", [rules, changed]) => advise(rules, changed)?,
        ("affected", [start, change, graph, path]) => {
            return Ok(json!(affected(start, change, graph, path)?));
        }
        ("referral", [previous, digest, adopted]) => referral(previous, digest, adopted)?,
        ("auditInput", [input]) => return audit_input(input),
        ("evaluate", [reference, measured]) => evaluate(reference, measured),
        ("qualifyAgent", [plan, observations]) => {
            if qualify(plan, observations)? {
                "REVIEW"
            } else {
                "HELD"
            }
        }
        ("reviewChange", [change]) => {
            if change["approved"] == true
                && change["comparison"] == "REVIEW"
                && change["preservesCoverage"] == true
                && change["replayed"] == true
            {
                "REQUALIFYING"
            } else {
                "HELD"
            }
        }
        _ => bail!("invalid assessment operation or arity: {operation}"),
    };
    Ok(json!(status))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r25_unresolved_principles_require_a_decision_even_for_a_prohibited_change() -> Result<()> {
        let prohibition = json!({"priority":1,"choice":"safety","prohibited":true});
        for other in [
            json!({"priority":1,"choice":"speed"}),
            json!({"choice":"speed"}),
        ] {
            for rules in [json!([prohibition, other]), json!([other, prohibition])] {
                assert_eq!(assess("advise", &[rules, json!(false)])?, "ESCALATE");
            }
        }
        assert_eq!(
            assess("advise", &[json!([prohibition]), json!(false)])?,
            "DECLINE"
        );
        Ok(())
    }
}
