pub mod delegated;
mod host;
pub(crate) mod publication;
mod source;

use crate::assessment::selection::{Candidate, Eligibility};
use crate::contract::{hash, parse};
use anyhow::{Context, Result, ensure};
pub use host::{monitor, scan, status, watch};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
pub(crate) use source::{FetchedIssue, IssueRef, IssueSnapshot, repository_parts};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Policy {
    target: String,
    base: String,
    interval_seconds: u64,
    max_delay_seconds: u64,
    timeout_seconds: u64,
    max_age_seconds: u64,
    sources: Vec<Source>,
    rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    id: String,
    role: Role,
    location: String,
}

impl Source {
    fn relative_file(&self) -> bool {
        self.role != Role::Github
            && !self.location.contains("://")
            && Path::new(&self.location).is_relative()
    }
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Role {
    Observation,
    Probe,
    Github,
}

#[derive(Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Measure {
    Failures,
    Reports,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Rule {
    id: String,
    version: u64,
    goal: String,
    priority: u64,
    measure: Measure,
    min_samples: u64,
    limit: u64,
    audience: String,
    expected: String,
    non_goals: String,
    hypothesis: String,
    refute: String,
}

fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn oid(id: &str) -> bool {
    id.len() == 40
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Policy {
    fn read(path: &Path) -> Result<(Self, Value)> {
        let raw = parse(&source::file(path)?)?;
        let p: Self = serde_json::from_value(raw.clone())?;
        ensure!(
            !p.target.trim().is_empty()
                && oid(&p.base)
                && (1..=86400).contains(&p.interval_seconds)
                && (1..=86400).contains(&p.max_delay_seconds)
                && (1..=3600).contains(&p.timeout_seconds)
                && p.max_age_seconds > 0
                && !p.rules.is_empty()
                && !p.sources.is_empty(),
            "INVALID_POLICY"
        );
        let mut ids = BTreeSet::new();
        let mut locations = BTreeSet::new();
        let mut repositories = BTreeSet::new();
        for s in &p.sources {
            ensure!(
                identifier(&s.id)
                    && ids.insert(&s.id)
                    && !s.location.trim().is_empty()
                    && locations.insert(&s.location)
                    && (s.role != Role::Github
                        || repositories.insert(s.location.to_ascii_lowercase())),
                "INVALID_SOURCE"
            );
        }
        let mut priorities = BTreeMap::new();
        let mut goals = BTreeMap::new();
        let mut rules = BTreeSet::new();
        for r in &p.rules {
            ensure!(
                identifier(&r.id)
                    && rules.insert(&r.id)
                    && identifier(&r.goal)
                    && r.version > 0
                    && r.priority > 0
                    && r.min_samples > 0
                    && [
                        &r.audience,
                        &r.expected,
                        &r.non_goals,
                        &r.hypothesis,
                        &r.refute
                    ]
                    .iter()
                    .all(|v| !v.trim().is_empty())
                    && priorities
                        .insert(r.priority, &r.goal)
                        .is_none_or(|old| old == &r.goal)
                    && goals
                        .insert(&r.goal, (r.priority, r.measure))
                        .is_none_or(|old| old == (r.priority, r.measure)),
                "INVALID_RULE"
            );
        }
        Ok((p, raw))
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Record {
    id: String,
    revision: u64,
    issuer: String,
    occurred_at: u64,
    rule: String,
    event: Event,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(
    deny_unknown_fields,
    tag = "type",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum Event {
    Metric {
        origin: String,
        window_start: u64,
        samples: u64,
        failures: u64,
    },
    Report {
        origin: String,
        status: State,
        title: String,
    },
    Probe {
        base: String,
        reproduced: bool,
        control_passed: bool,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum State {
    Open,
    Assigned,
    Resolved,
}

impl Record {
    fn check(&self, source: &Source, through: u64) -> Result<()> {
        if source.role == Role::Github {
            ensure!(self.revision <= through, "GITHUB_TIME");
        } else {
            ensure!(identifier(&self.rule), "INVALID_RECORD");
        }
        ensure!(
            identifier(&self.id)
                && self.revision > 0
                && !self.issuer.trim().is_empty()
                && self.occurred_at > 0
                && self.occurred_at <= through,
            "INVALID_RECORD"
        );
        let valid = match &self.event {
            Event::Metric {
                origin,
                window_start,
                samples,
                failures,
            } => {
                source.role == Role::Observation
                    && !origin.trim().is_empty()
                    && *window_start < self.occurred_at
                    && failures <= samples
            }
            Event::Report { origin, title, .. } => {
                source.role != Role::Probe && !origin.trim().is_empty() && !title.trim().is_empty()
            }
            Event::Probe { base, .. } => source.role == Role::Probe && oid(base),
        };
        ensure!(valid, "INVALID_EVIDENCE");
        Ok(())
    }
}

struct Draft {
    candidate: Candidate,
    detail: Value,
}

type Evidence<'a> = (&'a str, &'a Record);

fn assessment(
    assigned: bool,
    resolved: bool,
    samples: u64,
    min_samples: u64,
    impact: u64,
    limit: u64,
) -> (&'static str, Eligibility, &'static str) {
    if assigned {
        return ("DEFER", Eligibility::AlreadyAssigned, "ALREADY_ASSIGNED");
    }
    if resolved {
        return ("DECLINE", Eligibility::Resolved, "RESOLVED");
    }
    if samples < min_samples {
        return ("DEFER", Eligibility::Defer, "INSUFFICIENT_SAMPLES");
    }
    if impact <= limit {
        return ("DECLINE", Eligibility::Decline, "GOAL_MET");
    }
    ("PROPOSE", Eligibility::Eligible, "CONFIRMED_GAP")
}

fn origin_key(origin: &str) -> Cow<'_, str> {
    let Some((repo, number)) = origin
        .strip_prefix("github:")
        .and_then(|s| s.rsplit_once('#'))
    else {
        return Cow::Borrowed(origin);
    };
    let Ok(number) = number.parse::<u64>() else {
        return Cow::Borrowed(origin);
    };
    if number == 0 || repository_parts(repo).is_err() {
        return Cow::Borrowed(origin);
    }
    Cow::Owned(format!("github:{}#{number}", repo.to_ascii_lowercase()))
}

fn proposals(policy: &Policy, rows: &[Evidence<'_>]) -> Result<(Vec<Draft>, Vec<Value>)> {
    let mut groups = BTreeMap::<&str, Vec<Evidence>>::new();
    let mut unknown = vec![];
    let mut origins = BTreeMap::new();
    for &(source, record) in rows {
        let key = &record.rule;
        if let Event::Metric { origin, .. } | Event::Report { origin, .. } = &record.event {
            let origin = origin_key(origin);
            let mut event = json!(record.event);
            event["origin"] = json!(origin);
            let identity = (key, event);
            ensure!(
                origins
                    .insert(origin, identity.clone())
                    .is_none_or(|old| old == identity),
                "ORIGIN_CONFLICT"
            );
        }
        if !policy.rules.iter().any(|r| &r.id == key) {
            unknown.push(json!({"source":source,"record":record,"recommendation":"ESCALATE","reason":"UNMAPPED_RULE"}));
            continue;
        }
        groups.entry(key).or_default().push((source, record));
    }
    let mut periods = BTreeMap::new();
    let mut drafts = Vec::new();
    for rule in &policy.rules {
        let Some(records) = groups.get(rule.id.as_str()) else {
            continue;
        };
        let mut seen = BTreeSet::new();
        let mut basis = Vec::new();
        let mut samples = 0u64;
        let mut impact = 0u64;
        let mut assigned = false;
        let mut reports = 0;
        let mut active = 0;
        let mut window = None;
        let mut probes = BTreeSet::new();
        let mut first = u64::MAX;
        for &(source, r) in records {
            basis.push(
                json!({"source":source, "id":r.id,"revision":r.revision,"digest":hash(&json!(r))}),
            );
            if !matches!(r.event, Event::Probe { .. }) {
                first = first.min(r.occurred_at);
            }
            let (count, failures) = match &r.event {
                Event::Metric {
                    origin,
                    window_start,
                    samples,
                    failures,
                } => {
                    ensure!(rule.measure == Measure::Failures, "METRIC_UNIT_MISMATCH");
                    let period = (*window_start, r.occurred_at);
                    ensure!(
                        periods
                            .insert(&rule.goal, period)
                            .is_none_or(|old| old == period),
                        "PERIOD_MISMATCH"
                    );
                    window = Some(period);
                    if !seen.insert(origin_key(origin)) {
                        continue;
                    }
                    (*samples, *failures)
                }
                Event::Report { origin, status, .. } => {
                    if !seen.insert(origin_key(origin)) {
                        continue;
                    }
                    reports += 1;
                    assigned |= *status == State::Assigned;
                    if *status == State::Resolved {
                        continue;
                    }
                    active += 1;
                    if rule.measure == Measure::Reports {
                        (1, 1)
                    } else {
                        continue;
                    }
                }
                Event::Probe {
                    base,
                    reproduced,
                    control_passed,
                } => {
                    if base == &policy.base {
                        probes.insert((*reproduced, *control_passed));
                    }
                    continue;
                }
            };
            samples = samples.checked_add(count).context("COUNT_OVERFLOW")?;
            impact = impact.checked_add(failures).context("COUNT_OVERFLOW")?;
            ensure!(samples < (1 << 53), "COUNT_OVERFLOW");
        }
        if first == u64::MAX {
            continue;
        }
        let measured = assessment(
            assigned,
            reports > 0 && active == 0 && window.is_none(),
            samples,
            rule.min_samples,
            impact,
            rule.limit,
        );
        let (recommendation, eligibility, reason) = if probes.len() > 1 {
            ("ESCALATE", Eligibility::Escalate, "CONFLICTING_PROBES")
        } else if measured.1 == Eligibility::Eligible && !probes.contains(&(true, true)) {
            ("DEFER", Eligibility::Defer, "REPRODUCTION_REQUIRED")
        } else {
            measured
        };
        let candidate = Candidate {
            id: rule.id.clone(),
            version: 1,
            goal: rule.goal.clone(),
            priority: rule.priority,
            impact,
            first_seen: first,
            eligibility,
        };
        let detail = json!({"rule":rule,"window":window,"samples":samples,"observed":impact,
            "gap":impact.saturating_sub(rule.limit), "recommendation":recommendation,
            "reason":reason, "evidence":basis});
        drafts.push(Draft { candidate, detail });
    }
    Ok((drafts, unknown))
}
