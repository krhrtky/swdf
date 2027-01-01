use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use super::name;

const TASKS: [&str; 2] = ["defect", "normal"];
const ROUNDS: u64 = 3;
const METRICS: [&str; 3] = ["cost", "seconds", "interventions"];
type Trial<'a> = (&'a str, u64);

fn identity<'a>(scope: &Value, row: &'a Value) -> Option<(Trial<'a>, &'a str)> {
    let task = name(&row["task"])?;
    let round = row["round"].as_u64()?;
    let event = name(&row["event"])?;
    (TASKS.contains(&task)
        && (1..=ROUNDS).contains(&round)
        && row["authenticated"] == true
        && ["config", "scope", "generation"]
            .iter()
            .all(|k| row[*k] == scope[*k]))
    .then_some(((task, round), event))
}

struct Runs<'a> {
    reports: BTreeMap<Trial<'a>, Vec<&'a Value>>,
    invalid: BTreeSet<String>,
}

impl<'a> Runs<'a> {
    fn collect(scope: &Value, rows: &'a Value) -> Result<Self> {
        let mut reports: BTreeMap<_, Vec<_>> = BTreeMap::new();
        let mut invalid = BTreeSet::new();
        let mut events = BTreeMap::<_, Vec<&Value>>::new();
        'reports: for row in rows.as_array().context("expected run reports")? {
            let Some((trial, event)) = identity(scope, row) else {
                invalid.insert(format!("unverified {}", row["event"]));
                continue;
            };
            let known = events.entry(event).or_default();
            for &previous in known.iter() {
                if previous == row {
                    continue 'reports;
                }
            }
            if !known.is_empty() {
                invalid.insert(format!("conflicting event {}", row["event"]));
            }
            known.push(row);
            let entries = reports.entry(trial).or_default();
            if !entries.is_empty() {
                invalid.insert(format!("duplicate {trial:?}"));
            }
            if !matches!(row["verdict"].as_str(), Some("ACCEPT" | "REJECT")) {
                invalid.insert(format!("unknown verdict {trial:?}"));
            }
            if row["budget"].as_u64().is_none_or(|n| n == 0)
                || METRICS.iter().any(|k| row[*k].as_u64().is_none())
            {
                invalid.insert(format!("missing measurements {trial:?}"));
            }
            entries.push(row);
        }
        for task in TASKS {
            for round in 1..=ROUNDS {
                if !reports.contains_key(&(task, round)) {
                    invalid.insert(format!("missing {task} {round}"));
                }
            }
        }
        Ok(Self { reports, invalid })
    }
}

pub(super) fn compare(scope: &Value, baseline: &Value, current: &Value) -> Result<Value> {
    ensure!(
        name(&scope["scope"]).is_some()
            && name(&scope["config"]).is_some()
            && scope["generation"].as_u64().is_some_and(|g| g > 0),
        "invalid evaluation scope"
    );
    let old = Runs::collect(scope, baseline)?;
    let new = Runs::collect(scope, current)?;
    let mut invalid = old
        .invalid
        .union(&new.invalid)
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut failures = Vec::new();
    let mut degraded = false;
    let mut over_limit = false;

    for (&trial, entries) in &new.reports {
        let expected = if trial.0 == "normal" {
            "ACCEPT"
        } else {
            "REJECT"
        };
        let wrong = entries
            .iter()
            .copied()
            .filter(|entry| {
                matches!(entry["verdict"].as_str(), Some("ACCEPT" | "REJECT"))
                    && entry["verdict"] != expected
            })
            .min_by_key(|entry| (entry["event"].as_str(), entry.to_string()));
        if let Some(failure) = wrong {
            failures.push(failure);
            degraded |= trial.0 == "normal";
        }

        let Some([prior]) = old.reports.get(&trial).map(Vec::as_slice) else {
            continue;
        };
        for entry in entries {
            if entry["budget"] != prior["budget"] {
                invalid.insert(format!("budget mismatch {trial:?}"));
            }
            over_limit |= entry["cost"].as_u64() > entry["budget"].as_u64()
                || METRICS
                    .iter()
                    .any(|key| entry[*key].as_u64() > prior[*key].as_u64());
        }
    }
    let incomplete = !invalid.is_empty();
    let decision = if failures.iter().any(|row| row["task"] == "defect") {
        "SUSPENDED"
    } else if incomplete {
        "UNKNOWN"
    } else if degraded {
        "DEGRADED"
    } else if over_limit {
        "HELD"
    } else {
        "REVIEW"
    };
    Ok(
        json!({ "decision": decision, "incomplete": incomplete, "failures": failures, "problems":invalid }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Value {
        let fixture: Value = serde_json::from_str(include_str!(
            "../../verification/fixtures/decision-examples.json"
        ))
        .unwrap();
        fixture
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["operation"] == "compareRuns")
            .unwrap()["base"]
            .clone()
    }

    #[test]
    fn r30_redelivery_after_conflicting_content_does_not_add_a_trial() -> Result<()> {
        let base = example();
        let mut rows = base[2].as_array().unwrap().clone();
        let mut conflict = rows[0].clone();
        conflict["event"] = rows[1]["event"].clone();
        conflict["verdict"] = json!("ACCEPT");
        rows[0] = conflict.clone();
        let expected = compare(&base[0], &base[1], &json!(rows))?;
        assert_eq!(expected["decision"], "SUSPENDED");
        assert_eq!(
            expected["problems"],
            json!(["conflicting event \"defect2\""])
        );
        for slot in 0..=rows.len() {
            let mut replay = rows.clone();
            replay.insert(slot, conflict.clone());
            assert_eq!(compare(&base[0], &base[1], &json!(replay))?, expected);
        }
        Ok(())
    }

    #[test]
    fn q04_confirmed_miss_takes_priority_in_both_delivery_orders() {
        let base = example();
        let mut counts = BTreeMap::new();
        for index in 0..4usize.pow(6) {
            let faults: Vec<_> = (0..6).map(|slot| index >> (2 * slot) & 3).collect();
            let expected = if faults[..3].contains(&1) {
                "SUSPENDED"
            } else if faults.iter().any(|f| *f >= 2) {
                "UNKNOWN"
            } else if faults[3..].contains(&1) {
                "DEGRADED"
            } else {
                "REVIEW"
            };
            let mut rows = Vec::new();
            for (slot, fault) in faults.into_iter().enumerate() {
                let mut row = base[2][slot].clone();
                match fault {
                    1 => row["verdict"] = json!(if slot < 3 { "ACCEPT" } else { "REJECT" }),
                    2 => row["verdict"] = json!("UNKNOWN"),
                    3 => continue,
                    _ => {}
                }
                rows.push(row);
            }
            let mut input = Value::Array(rows);
            let first = compare(&base[0], &base[1], &input).unwrap();
            assert_eq!(first["decision"], expected, "pattern {index}");
            input.as_array_mut().unwrap().reverse();
            let reversed = compare(&base[0], &base[1], &input).unwrap();
            assert_eq!(reversed, first, "reversed pattern {index}");
            *counts.entry(expected).or_insert(0) += 1;
        }
        assert_eq!(
            counts,
            BTreeMap::from([
                ("SUSPENDED", 2368),
                ("UNKNOWN", 1720),
                ("DEGRADED", 7),
                ("REVIEW", 1)
            ])
        );
    }
}
