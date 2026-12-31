use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub key: String,
    pub merge: String,
    pub revision: String,
    pub confirmed_at: u64,
    pub deadline: u64,
    pub delegated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub id: String,
    pub key: String,
    pub merge: String,
    pub revision: String,
    pub observed_at: u64,
    pub received_at: u64,
    pub authenticated: bool,
    pub result: Finding,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Finding {
    Met,
    Unmet,
    Miss,
    Inconclusive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Wait,
    Observed,
    Reevaluate,
    NoExpansion,
    Overdue,
    Suspended,
    Review,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Wait => "WAIT",
            Self::Observed => "OBSERVED",
            Self::Reevaluate => "REEVALUATE",
            Self::NoExpansion => "NO_EXPANSION",
            Self::Overdue => "OVERDUE",
            Self::Suspended => "SUSPENDED",
            Self::Review => "REVIEW",
        }
    }
}

impl Plan {
    fn matches(&self, report: &Report) -> bool {
        report.authenticated
            && !report.id.trim().is_empty()
            && report.key == self.key
            && report.merge == self.merge
            && report.revision == self.revision
    }

    fn conflicting(&self) -> Outcome {
        if self.delegated {
            Outcome::Suspended
        } else {
            Outcome::Review
        }
    }
}

pub fn evaluate(plan: &Plan, reports: &[Report], now: u64) -> Outcome {
    let matching = reports.iter().filter(|r| plan.matches(r));
    if matching.clone().any(|r| r.result == Finding::Miss) {
        return Outcome::Suspended;
    }
    if [&plan.key, &plan.merge, &plan.revision]
        .iter()
        .any(|id| id.trim().is_empty())
        || now < plan.confirmed_at
    {
        return plan.conflicting();
    }

    let timely = matching.filter(|r| {
        plan.confirmed_at <= r.observed_at
            && r.observed_at <= r.received_at
            && r.received_at <= now
            && r.received_at < plan.deadline
    });
    let mut seen = BTreeMap::new();
    let mut outcome = Outcome::Wait;
    for report in timely {
        let evidence = (report.observed_at, report.result);
        if seen
            .insert(&report.id, evidence)
            .is_some_and(|old| old != evidence)
        {
            return plan.conflicting();
        }
        let next = match report.result {
            Finding::Met => Outcome::Observed,
            Finding::Unmet => Outcome::Reevaluate,
            Finding::Inconclusive => continue,
            Finding::Miss => return Outcome::Suspended,
        };
        if outcome != Outcome::Wait && next != outcome {
            return plan.conflicting();
        }
        outcome = next;
    }
    if outcome != Outcome::Wait || now < plan.deadline {
        return outcome;
    }
    if plan.delegated {
        Outcome::Overdue
    } else {
        Outcome::NoExpansion
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Hypothesis<'a> {
    pub goal: &'a str,
    pub version: u64,
    pub method: &'a str,
}

pub fn may_refer(
    plan: &Plan,
    reports: &[Report],
    now: u64,
    previous: Hypothesis<'_>,
    proposed: Hypothesis<'_>,
) -> bool {
    plan.delegated
        && previous.version > 0
        && !previous.goal.trim().is_empty()
        && previous.goal == proposed.goal
        && previous.version == proposed.version
        && !previous.method.trim().is_empty()
        && !proposed.method.trim().is_empty()
        && previous.method != proposed.method
        && evaluate(plan, reports, now) == Outcome::Reevaluate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(delegated: bool) -> Plan {
        Plan {
            key: "K".into(),
            merge: "M".into(),
            revision: "r1".into(),
            confirmed_at: 10,
            deadline: 20,
            delegated,
        }
    }

    fn report(id: &str, result: Finding) -> Report {
        Report {
            id: id.into(),
            key: "K".into(),
            merge: "M".into(),
            revision: "r1".into(),
            observed_at: 10,
            received_at: 19,
            authenticated: true,
            result,
        }
    }

    #[test]
    fn a51_requires_timely_authenticated_evidence_for_the_merged_revision() {
        let valid = report("a", Finding::Met);
        let invalid = [
            Report {
                key: "other".into(),
                ..valid.clone()
            },
            Report {
                merge: "old".into(),
                ..valid.clone()
            },
            Report {
                revision: "r0".into(),
                ..valid.clone()
            },
            Report {
                authenticated: false,
                ..valid.clone()
            },
            Report {
                observed_at: 9,
                ..valid.clone()
            },
            Report {
                observed_at: 20,
                ..valid.clone()
            },
            Report {
                received_at: 20,
                ..valid.clone()
            },
            Report {
                received_at: 21,
                ..valid.clone()
            },
        ];
        assert_eq!(evaluate(&plan(true), &invalid, 19), Outcome::Wait);
        assert_eq!(evaluate(&plan(true), &invalid, 21), Outcome::Overdue);
        assert_eq!(evaluate(&plan(false), &invalid, 21), Outcome::NoExpansion);
        let replay = Report {
            received_at: 20,
            ..valid.clone()
        };
        assert_eq!(
            evaluate(&plan(true), &[replay, valid.clone(), valid], 21),
            Outcome::Observed
        );
    }

    #[test]
    fn a52_unmet_goal_is_evidence_only_for_another_method_of_the_same_goal() {
        let original = Hypothesis {
            goal: "pagination",
            version: 1,
            method: "api",
        };
        let alternative = Hypothesis {
            method: "ui",
            ..original
        };
        let report = report("a", Finding::Unmet);
        let reports = [report.clone(), report];
        let eligible = |candidate| may_refer(&plan(true), &reports, 19, original, candidate);
        assert!(eligible(alternative));
        assert!(!eligible(original));
        assert!(!eligible(Hypothesis {
            version: 2,
            ..alternative
        }));
        assert!(!eligible(Hypothesis {
            goal: "search",
            ..alternative
        }));
        assert!(!may_refer(
            &plan(false),
            &reports,
            19,
            original,
            alternative
        ));
        assert!(!may_refer(&plan(true), &[], 19, original, alternative));
    }

    #[test]
    fn a53_confirmed_miss_survives_conflicts_and_late_success() {
        let met = report("a", Finding::Met);
        let unmet = report("b", Finding::Unmet);
        assert_eq!(
            evaluate(&plan(true), std::slice::from_ref(&unmet), 19),
            Outcome::Reevaluate
        );
        let mut evidence = vec![met.clone(), unmet];
        assert_eq!(evaluate(&plan(true), &evidence, 19), Outcome::Suspended);
        assert_eq!(evaluate(&plan(false), &evidence, 19), Outcome::Review);
        evidence.push(Report {
            received_at: 22,
            ..report("c", Finding::Miss)
        });
        evidence.push(Report {
            received_at: 23,
            ..met
        });
        for _ in 0..2 {
            for delegated in [false, true] {
                assert_eq!(
                    evaluate(&plan(delegated), &evidence, 23),
                    Outcome::Suspended
                );
            }
            evidence.reverse();
        }
    }
}
