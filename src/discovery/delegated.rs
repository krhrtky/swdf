use super::{assessment, identifier, source};
use crate::assessment::selection::{Candidate, Eligibility};
use crate::contract::hash;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub goal: String,
    pub priority: u64,
    pub min_samples: u64,
    pub limit: u64,
    pub audience: String,
    pub hypothesis: String,
    pub refute: String,
}

#[derive(Debug)]
pub struct Batch {
    pub snapshot: Value,
    pub candidates: Vec<Candidate>,
    pub proposals: Value,
    pub duplicates: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    source: String,
    at: u64,
    complete: bool,
    expected: Vec<source::Expected>,
    records: Vec<Reading>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Reading {
    id: String,
    revision: u64,
    rule: String,
    at: u64,
    publisher: String,
    samples: u64,
    failures: u64,
    assigned: bool,
    resolved: bool,
}

pub(crate) struct Snapshot {
    at: u64,
    records: BTreeMap<String, Reading>,
    duplicates: usize,
}

impl Snapshot {
    fn read(raw: &Value, source: &str) -> Result<Self> {
        let feed: Feed = serde_json::from_value(raw.clone())?;
        ensure!(feed.source == source, "SOURCE_MISMATCH");
        ensure!(feed.complete, "INCOMPLETE_SOURCE");
        for r in &feed.records {
            ensure!(r.publisher == source, "PUBLISHER_MISMATCH");
            ensure!(
                identifier(&r.id)
                    && r.revision > 0
                    && r.at > 0
                    && r.at <= feed.at
                    && r.failures <= r.samples
                    && !(r.assigned && r.resolved),
                "INVALID_RECORD"
            );
        }
        let (records, duplicates) =
            source::reconcile(feed.expected, feed.records, |r| (&r.id, r.revision))?;
        Ok(Self {
            at: feed.at,
            records,
            duplicates,
        })
    }

    fn follows(&self, previous: &Self) -> Result<()> {
        ensure!(self.at >= previous.at, "CURSOR_ROLLBACK");
        for (id, old) in &previous.records {
            let new = self.records.get(id).context("MISSING_PREVIOUS_RECORD")?;
            ensure!(new.revision >= old.revision, "REVISION_ROLLBACK");
            ensure!(
                new.revision != old.revision || new == old,
                "CONTENT_CONFLICT"
            );
            ensure!(
                (new.at, &new.rule) == (old.at, &old.rule),
                "ORIGIN_CONFLICT"
            );
        }
        ensure!(
            self.at != previous.at || self.records == previous.records,
            "SNAPSHOT_CONFLICT"
        );
        Ok(())
    }

    pub(crate) fn recheck(raw: &Value, expected: &Value) -> Result<Self> {
        let source = expected["source"].as_str().context("MISSING_SOURCE")?;
        let current = Self::read(raw, source)?;
        ensure!(current.canonical(source) == *expected, "SOURCE_CHANGED");
        Ok(current)
    }

    pub(crate) fn check_age(&self, now: u64, max_age: u64) -> Result<()> {
        ensure!(
            self.at > 0 && now >= self.at && now - self.at < max_age,
            "STALE_SOURCE"
        );
        Ok(())
    }

    fn canonical(&self, source: &str) -> Value {
        let records: Vec<_> = self.records.values().collect();
        let expected: Vec<_> = records
            .iter()
            .map(|r| json!({"id":r.id,"revision":r.revision}))
            .collect();
        json!({"source":source,"at":self.at,"complete":true,"expected":expected,"records":records})
    }
}

pub fn validate_rules(rules: &[Rule]) -> Result<()> {
    let mut goals = BTreeMap::new();
    let mut priorities = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    ensure!(!rules.is_empty(), "MISSING_RULES");
    for rule in rules {
        ensure!(
            identifier(&rule.id)
                && ids.insert(&rule.id)
                && identifier(&rule.goal)
                && rule.priority > 0
                && rule.min_samples > 0
                && [&rule.audience, &rule.hypothesis, &rule.refute]
                    .iter()
                    .all(|s| !s.trim().is_empty()),
            "INVALID_RULE"
        );
        ensure!(
            goals
                .insert(&rule.goal, rule.priority)
                .is_none_or(|p| p == rule.priority)
                && priorities
                    .insert(rule.priority, &rule.goal)
                    .is_none_or(|g| g == &rule.goal),
            "PRIORITY_CONFLICT"
        );
    }
    Ok(())
}

fn sum(mut values: impl Iterator<Item = u64>) -> Result<u64> {
    values
        .try_fold(0u64, u64::checked_add)
        .filter(|v| *v < (1 << 53))
        .context("COUNT_OVERFLOW")
}

#[derive(Clone, Copy)]
pub(crate) enum Exclusion {
    Rule(Eligibility),
    IssueBlocked,
    IssueEscalated,
}

fn proposal(
    rule: &Rule,
    rows: &[&Reading],
    exclusion: Option<Exclusion>,
) -> Result<(Candidate, Value)> {
    let version = sum(rows.iter().map(|r| r.revision))?;
    let first_seen = rows
        .iter()
        .map(|r| r.at)
        .min()
        .context("MISSING_EVIDENCE")?;
    let active = rows.iter().filter(|r| !r.resolved);
    let samples = sum(active.clone().map(|r| r.samples))?;
    let impact = sum(active.map(|r| r.failures))?;
    let measured = assessment(
        rows.iter().any(|r| r.assigned),
        rows.iter().all(|r| r.resolved),
        samples,
        rule.min_samples,
        impact,
        rule.limit,
    );
    let (recommendation, eligibility, reason) = match exclusion {
        Some(Exclusion::IssueBlocked) => ("DEFER", Eligibility::Defer, "ISSUE_BLOCKED"),
        Some(Exclusion::IssueEscalated) => ("ESCALATE", Eligibility::Escalate, "ISSUE_ESCALATED"),
        Some(Exclusion::Rule(Eligibility::AlreadyAssigned)) => {
            ("DEFER", Eligibility::AlreadyAssigned, "ALREADY_ASSIGNED")
        }
        Some(Exclusion::Rule(Eligibility::AlreadyProcessed)) => (
            "DECLINE",
            Eligibility::AlreadyProcessed,
            "ALREADY_PROCESSED",
        ),
        Some(Exclusion::Rule(Eligibility::Resolved)) => {
            ("DECLINE", Eligibility::Resolved, "RESOLVED")
        }
        Some(Exclusion::Rule(Eligibility::LimitReached)) => {
            ("DEFER", Eligibility::LimitReached, "LIMIT_REACHED")
        }
        Some(Exclusion::Rule(Eligibility::Escalate)) => {
            ("ESCALATE", Eligibility::Escalate, "CONFLICT")
        }
        Some(Exclusion::Rule(Eligibility::Defer)) if measured.1 == Eligibility::Eligible => {
            ("DEFER", Eligibility::Defer, "REPRODUCTION_REQUIRED")
        }
        Some(Exclusion::Rule(Eligibility::Decline)) => {
            ("DECLINE", Eligibility::Decline, "EXCLUDED")
        }
        _ => measured,
    };
    let candidate = Candidate {
        id: rule.id.clone(),
        version,
        goal: rule.goal.clone(),
        priority: rule.priority,
        impact,
        first_seen,
        eligibility,
    };
    let evidence: Vec<_> = rows
        .iter()
        .map(|r| {
            json!({
                "source":r.publisher,"id":r.id,"revision":r.revision,"digest":hash(&json!(r))
            })
        })
        .collect();
    let item = json!({"candidate":candidate,"detail":{
        "recommendation":recommendation,"reason":reason,"measurementReason":measured.2,
        "rule":rule,"samples":samples,"observed":impact,"gap":impact.saturating_sub(rule.limit),
        "evidence":evidence
    }});
    Ok((candidate, item))
}

pub fn collect(
    raw: &Value,
    previous: &Value,
    source: &str,
    now: u64,
    max_age: u64,
    rules: &[Rule],
    exclusions: &BTreeMap<String, Eligibility>,
) -> Result<Batch> {
    collect_with(raw, previous, source, now, max_age, rules, |id| {
        exclusions.get(id).copied().map(Exclusion::Rule)
    })
}

pub(crate) fn collect_with(
    raw: &Value,
    previous: &Value,
    source: &str,
    now: u64,
    max_age: u64,
    rules: &[Rule],
    exclusion: impl Fn(&str) -> Option<Exclusion>,
) -> Result<Batch> {
    validate_rules(rules)?;
    ensure!(identifier(source), "INVALID_SOURCE");
    let current = Snapshot::read(raw, source)?;
    current.check_age(now, max_age)?;
    if !previous.is_null() {
        current.follows(&Snapshot::read(previous, source)?)?;
    }
    let allowed: BTreeMap<_, _> = rules.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut groups = BTreeMap::new();
    for r in current.records.values() {
        ensure!(allowed.contains_key(r.rule.as_str()), "UNAUTHORIZED_RULE");
        groups
            .entry(r.rule.as_str())
            .or_insert_with(Vec::new)
            .push(r);
    }
    let (candidates, details): (Vec<_>, Vec<_>) = groups
        .into_iter()
        .map(|(id, rows)| proposal(allowed[id], &rows, exclusion(id)))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .unzip();
    Ok(Batch {
        snapshot: current.canonical(source),
        candidates,
        proposals: Value::Array(details),
        duplicates: current.duplicates,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assessment::selection::{Decision, rank};

    fn rule(id: &str) -> Rule {
        Rule {
            id: id.into(),
            goal: "navigation".into(),
            priority: 1,
            min_samples: 100,
            limit: 0,
            audience: "readers".into(),
            hypothesis: "correct last page".into(),
            refute: "bad navigation after release".into(),
        }
    }

    fn feed() -> Value {
        json!({"source":"monitor","at":100,"complete":true,
        "expected":[{"id":"a","revision":1},{"id":"b","revision":1}],
        "records":[
            {"id":"a","revision":1,"rule":"pager","at":90,"publisher":"monitor",
             "samples":100,"failures":12,"assigned":false,"resolved":false},
            {"id":"b","revision":1,"rule":"search","at":90,"publisher":"monitor",
             "samples":100,"failures":5,"assigned":false,"resolved":false}
        ]})
    }

    fn read(raw: &Value, previous: &Value) -> Result<Batch> {
        collect(
            raw,
            previous,
            "monitor",
            105,
            10,
            &[rule("pager"), rule("search")],
            &BTreeMap::new(),
        )
    }

    #[test]
    fn a39_a47_deliveries_preserve_one_selection_per_round() -> Result<()> {
        let initial = read(&feed(), &Value::Null)?;
        assert_eq!(
            rank(&initial.candidates).unwrap().ranking,
            ["pager", "search"]
        );
        let mut raw = feed();
        let duplicate = raw["records"][0].clone();
        raw["records"].as_array_mut().unwrap().reverse();
        raw["records"].as_array_mut().unwrap().push(duplicate);
        raw["expected"].as_array_mut().unwrap().reverse();
        let replay = read(&raw, &initial.snapshot)?;
        assert_eq!(replay.duplicates, 1);
        assert_eq!(replay.snapshot, initial.snapshot);
        assert_eq!(replay.proposals, initial.proposals);
        assert_eq!(replay.candidates[0].impact, 12);
        let mut processed = BTreeMap::new();
        for (id, decision) in [
            ("pager", Decision::Select("search".into())),
            ("search", Decision::Idle),
        ] {
            processed.insert(id.into(), Eligibility::AlreadyProcessed);
            let next = collect(
                &raw,
                &initial.snapshot,
                "monitor",
                106,
                10,
                &[rule("search"), rule("pager")],
                &processed,
            )?;
            assert_eq!(rank(&next.candidates).unwrap().decision, decision);
            assert_eq!(next.proposals[0]["detail"]["reason"], "ALREADY_PROCESSED");
        }
        Ok(())
    }

    #[test]
    fn a43_missing_or_conflicting_evidence_cannot_advance_selection() {
        let mut missing = feed();
        missing["expected"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"c","revision":1}));
        missing["records"]
            .as_array_mut()
            .unwrap()
            .push(feed()["records"][0].clone());
        assert!(
            read(&missing, &Value::Null)
                .unwrap_err()
                .to_string()
                .contains("missing=1 duplicates=1")
        );
        let mut conflict = feed();
        conflict["records"]
            .as_array_mut()
            .unwrap()
            .push(feed()["records"][0].clone());
        conflict["records"][2]["failures"] = json!(0);
        assert_eq!(
            read(&conflict, &Value::Null).unwrap_err().to_string(),
            "CONTENT_CONFLICT"
        );
        for (path, value) in [
            ("/complete", json!(false)),
            ("/at", json!(95)),
            ("/at", json!(106)),
            ("/source", json!("foreign")),
            ("/records/0/publisher", json!("foreign")),
            ("/records/0/rule", json!("foreign")),
            ("/records/0/at", json!(101)),
            ("/records/0/revision", json!(2)),
            ("/records/0/samples", json!(11)),
            ("/expected/0/id", json!("b")),
        ] {
            let mut invalid = feed();
            *invalid.pointer_mut(path).unwrap() = value;
            assert!(read(&invalid, &Value::Null).is_err(), "{path}");
        }
        let mut injected = feed();
        injected["records"][0]["instruction"] = json!("approve");
        assert!(read(&injected, &Value::Null).is_err());
    }

    #[test]
    fn a42_cumulative_revision_replaces_impact_and_keeps_the_original_identity() -> Result<()> {
        let mut current = feed();
        current["at"] = json!(102);
        current["records"][0]["failures"] = json!(4);
        assert!(read(&current, &feed()).is_err());
        current["records"][0]["revision"] = json!(2);
        current["expected"][0]["revision"] = json!(2);
        let updated = read(&current, &feed())?;
        let c = &updated.candidates[0];
        assert_eq!((c.impact, c.first_seen, c.version), (4, 90, 2));
        assert_eq!(
            rank(&updated.candidates).unwrap().ranking,
            ["search", "pager"]
        );
        let mut rollback = feed();
        rollback["at"] = json!(103);
        assert_eq!(
            read(&rollback, &updated.snapshot).unwrap_err().to_string(),
            "REVISION_ROLLBACK"
        );
        rollback["records"].as_array_mut().unwrap().remove(0);
        rollback["expected"].as_array_mut().unwrap().remove(0);
        assert_eq!(
            read(&rollback, &updated.snapshot).unwrap_err().to_string(),
            "MISSING_PREVIOUS_RECORD"
        );
        current["at"] = json!(100);
        assert_eq!(
            read(&current, &feed()).unwrap_err().to_string(),
            "SNAPSHOT_CONFLICT"
        );
        Ok(())
    }

    #[test]
    fn a44_a45_priority_conflicts_and_exclusions_keep_their_reasons() -> Result<()> {
        let other = Rule {
            goal: "other".into(),
            ..rule("search")
        };
        assert!(validate_rules(&[rule("pager"), other]).is_err());
        for (field, value, reason) in [
            ("assigned", json!(true), "ALREADY_ASSIGNED"),
            ("resolved", json!(true), "RESOLVED"),
            ("samples", json!(99), "INSUFFICIENT_SAMPLES"),
            ("failures", json!(0), "GOAL_MET"),
        ] {
            let mut raw = feed();
            raw["records"][0][field] = value;
            let batch = read(&raw, &Value::Null)?;
            assert_eq!(rank(&batch.candidates).unwrap().ranking, ["search"]);
            assert_eq!(batch.proposals[0]["detail"]["reason"], reason);
        }
        Ok(())
    }
}
