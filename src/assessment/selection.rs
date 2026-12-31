use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Eligibility {
    Eligible,
    Decline,
    Defer,
    Escalate,
    AlreadyAssigned,
    Resolved,
    AlreadyProcessed,
    LimitReached,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub id: String,
    pub version: u64,
    pub goal: String,
    pub priority: u64,
    pub impact: u64,
    pub first_seen: u64,
    pub eligibility: Eligibility,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub pending_operation: bool,
    pub authorized: bool,
    pub complete: bool,
    pub remaining_orders: u64,
    pub remaining_budget: u64,
    pub reservation: u64,
    pub occupied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Decision {
    Reconcile,
    Held,
    Wait,
    Idle,
    Select(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Selection {
    pub decision: Decision,
    pub ranking: Vec<String>,
    pub excluded: BTreeMap<String, Eligibility>,
}

pub(crate) fn rank(candidates: &[Candidate]) -> Option<Selection> {
    let mut priorities = BTreeMap::new();
    let mut goals = BTreeMap::new();
    let mut versions = BTreeMap::new();
    let mut latest: BTreeMap<&str, &Candidate> = BTreeMap::new();
    for c in candidates {
        if c.priority == 0
            || c.version == 0
            || c.goal.trim().is_empty()
            || c.id.trim().is_empty()
            || !c.id.is_ascii()
            || priorities
                .insert(&c.goal, c.priority)
                .is_some_and(|p| p != c.priority)
            || goals
                .insert(c.priority, &c.goal)
                .is_some_and(|g| g != &c.goal)
            || versions
                .insert((&c.id, c.version), c)
                .is_some_and(|old| old != c)
        {
            return None;
        }
        if latest
            .get(c.id.as_str())
            .is_none_or(|old| c.version > old.version)
        {
            latest.insert(&c.id, c);
        }
    }
    let (mut eligible, excluded): (Vec<_>, Vec<_>) = latest
        .into_values()
        .partition(|c| c.eligibility == Eligibility::Eligible);
    eligible.sort_unstable_by_key(|c| (c.priority, Reverse(c.impact), c.first_seen, &c.id));
    let decision = eligible
        .first()
        .map_or(Decision::Idle, |first| Decision::Select(first.id.clone()));
    Some(Selection {
        decision,
        ranking: eligible.into_iter().map(|c| c.id.clone()).collect(),
        excluded: excluded
            .into_iter()
            .map(|c| (c.id.clone(), c.eligibility))
            .collect(),
    })
}

pub fn select(scope: Scope, candidates: &[Candidate]) -> Selection {
    let stop = |decision| Selection {
        decision,
        ranking: Vec::new(),
        excluded: BTreeMap::new(),
    };
    if scope.pending_operation {
        return stop(Decision::Reconcile);
    }
    if !scope.authorized
        || !scope.complete
        || scope.remaining_orders == 0
        || scope.reservation == 0
        || scope.remaining_budget < scope.reservation
    {
        return stop(Decision::Held);
    }
    let Some(ranked) = rank(candidates) else {
        return stop(Decision::Held);
    };
    if scope.occupied {
        return stop(Decision::Wait);
    }
    ranked
}

#[cfg(test)]
mod tests {
    use super::*;

    const READY: Scope = Scope {
        pending_operation: false,
        authorized: true,
        complete: true,
        remaining_orders: 1,
        remaining_budget: 5,
        reservation: 5,
        occupied: false,
    };

    fn candidate(id: &str, priority: u64, impact: u64, first_seen: u64) -> Candidate {
        Candidate {
            id: id.into(),
            version: 1,
            goal: format!("g{priority}"),
            priority,
            impact,
            first_seen,
            eligibility: Eligibility::Eligible,
        }
    }

    fn check_permutations(items: &mut [Candidate], offset: usize) -> usize {
        if offset == items.len() {
            let choice = select(READY, items);
            assert_eq!(choice.ranking, ["d", "a", "b", "c", "e"]);
            assert_eq!(choice.decision, Decision::Select("d".into()));
            return 1;
        }
        (offset..items.len())
            .map(|i| {
                items.swap(offset, i);
                let count = check_permutations(items, offset + 1);
                items.swap(offset, i);
                count
            })
            .sum()
    }

    #[test]
    fn a44_ranking_is_independent_of_delivery_order() {
        let mut items = [
            candidate("a", 1, 5, 10),
            candidate("b", 1, 5, 10),
            candidate("c", 1, 5, 11),
            candidate("d", 1, 6, 12),
            candidate("e", 2, 100, 9),
        ];
        assert_eq!(check_permutations(&mut items, 0), 120);
        items[4].priority = 1;
        assert_eq!(select(READY, &items).decision, Decision::Held);
    }

    #[test]
    fn a45_only_the_latest_eligible_version_can_be_selected() {
        let first = candidate("a", 1, 50, 9);
        let newer = Candidate {
            version: 2,
            eligibility: Eligibility::AlreadyAssigned,
            ..first.clone()
        };
        let pending = [newer.clone(), first.clone(), newer.clone()];
        assert_eq!(select(READY, &pending).decision, Decision::Idle);
        let mixed = [newer, first, candidate("b", 1, 1, 10)];
        let choice = select(READY, &mixed);
        assert_eq!(choice.decision, Decision::Select("b".into()));
        assert_eq!(choice.excluded["a"], Eligibility::AlreadyAssigned);
        let conflict = [candidate("x", 1, 2, 9), candidate("x", 1, 1, 9)];
        assert_eq!(select(READY, &conflict).decision, Decision::Held);
    }

    #[test]
    fn r33_reconciliation_precedes_holds_and_busy_scopes() {
        let busy = Scope {
            occupied: true,
            ..READY
        };
        let held = Scope {
            remaining_budget: 4,
            ..busy
        };
        let pending = Scope {
            pending_operation: true,
            ..held
        };
        for (scope, decision) in [
            (pending, Decision::Reconcile),
            (held, Decision::Held),
            (busy, Decision::Wait),
            (READY, Decision::Idle),
            (
                Scope {
                    complete: false,
                    ..READY
                },
                Decision::Held,
            ),
            (
                Scope {
                    authorized: false,
                    ..READY
                },
                Decision::Held,
            ),
            (
                Scope {
                    remaining_orders: 0,
                    ..READY
                },
                Decision::Held,
            ),
        ] {
            assert_eq!(select(scope, &[]).decision, decision);
        }
    }
}
