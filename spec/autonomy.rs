use std::cmp::Reverse;

#[derive(Clone, Copy)]
enum Activity {
    Free,
    Running,
    Observing,
    Unresolved,
}

#[derive(Clone, Copy)]
struct Snapshot {
    activity: Activity,
    qualified: bool,
    delegation_current: bool,
    now: u64,
    expires_at: u64,
    intake_complete: bool,
    evidence_trusted: bool,
    remaining_orders: u64,
    remaining: u64,
    reservation: u64,
}

#[derive(Clone, Copy)]
struct Candidate<'a> {
    id: &'a str,
    goal_priority: u64,
    impact: u64,
    first_seen: u64,
    recommendation: &'a str,
    profile_matches: bool,
    reproduced: bool,
    claimed_or_processed: bool,
}

#[derive(Debug, PartialEq)]
enum Decision<'a> {
    Reconcile,
    Held,
    Wait,
    Idle,
    Select(&'a str),
}

use Activity::*;
use Decision::*;

fn select<'a>(s: Snapshot, candidates: &[Candidate<'a>]) -> Decision<'a> {
    if matches!(s.activity, Unresolved) {
        return Reconcile;
    }
    if !s.qualified
        || !s.delegation_current
        || s.now == 0
        || s.now >= s.expires_at
        || !s.intake_complete
        || !s.evidence_trusted
        || s.remaining_orders == 0
        || s.reservation == 0
        || s.remaining < s.reservation
    {
        return Held;
    }
    if matches!(s.activity, Running | Observing) {
        return Wait;
    }
    candidates
        .iter()
        .filter(|c| {
            c.recommendation == "PROPOSE"
                && c.profile_matches
                && c.reproduced
                && !c.claimed_or_processed
        })
        .min_by_key(|c| (c.goal_priority, Reverse(c.impact), c.first_seen, c.id))
        .map_or(Idle, |c| Select(c.id))
}

#[derive(Clone, Copy)]
struct Observation<'a> {
    merge: &'a str,
    at: u64,
    received: u64,
    met: Option<bool>,
    missed: bool,
}

#[derive(Debug, PartialEq)]
enum FollowUp {
    Pending,
    Overdue,
    Observed,
    Reevaluate,
    Suspended,
}

fn follow_up(
    merge: &str,
    confirmed: u64,
    deadline: u64,
    now: u64,
    authenticated: &[Observation],
) -> FollowUp {
    let reports = authenticated
        .iter()
        .filter(|r| r.merge == merge && r.received <= now);
    if reports.clone().any(|r| r.missed) {
        return FollowUp::Suspended;
    }
    let timely = reports
        .filter(|r| confirmed <= r.at && r.at <= r.received && r.received < deadline)
        .filter_map(|r| r.met);
    match (timely.clone().min(), timely.max()) {
        (Some(true), Some(true)) => FollowUp::Observed,
        (Some(false), Some(false)) => FollowUp::Reevaluate,
        (Some(false), Some(true)) => FollowUp::Suspended,
        _ if now >= deadline => FollowUp::Overdue,
        _ => FollowUp::Pending,
    }
}

fn verify_follow_up() {
    use FollowUp::*;
    let good = Observation {
        merge: "M1",
        at: 101,
        received: 102,
        met: Some(true),
        missed: false,
    };
    let unmet = Observation {
        met: Some(false),
        ..good
    };
    let late = Observation {
        received: 110,
        ..good
    };
    let miss = Observation {
        missed: true,
        ..late
    };
    let other = Observation {
        merge: "M2",
        ..good
    };
    let evaluate = |now, reports: &[Observation]| follow_up("M1", 100, 110, now, reports);
    assert_eq!(evaluate(101, &[good]), Pending);
    assert_eq!(evaluate(109, &[other]), Pending);
    assert_eq!(evaluate(110, &[]), Overdue);
    assert_eq!(evaluate(110, &[late]), Overdue);
    assert_eq!(evaluate(110, &[good, good]), Observed);
    assert_eq!(evaluate(110, &[unmet, unmet]), Reevaluate);
    assert_eq!(evaluate(110, &[unmet, good]), Suspended);
    assert_eq!(evaluate(110, &[good, miss]), Suspended);
    assert_eq!(evaluate(110, &[miss, good]), Suspended);
}

fn verify_orders(s: Snapshot, pool: [Candidate; 5], first: usize) -> usize {
    if first == pool.len() {
        let expected = ["d", "a", "b", "c", "e"];
        for (i, id) in expected.iter().enumerate() {
            let remaining = pool.map(|c| Candidate {
                claimed_or_processed: expected[..i].contains(&c.id),
                ..c
            });
            assert_eq!(select(s, &remaining), Select(id));
        }
        return 1;
    }
    (first..pool.len())
        .map(|i| {
            let mut next = pool;
            next.swap(first, i);
            verify_orders(s, next, first + 1)
        })
        .sum()
}

#[cfg_attr(test, test)]
pub fn verify_examples() {
    verify_follow_up();
    let ready = Snapshot {
        activity: Free,
        qualified: true,
        delegation_current: true,
        now: 99,
        expires_at: 100,
        intake_complete: true,
        evidence_trusted: true,
        remaining_orders: 1,
        remaining: 10,
        reservation: 10,
    };
    let a = Candidate {
        id: "a",
        goal_priority: 1,
        impact: 5,
        first_seen: 20,
        recommendation: "PROPOSE",
        profile_matches: true,
        reproduced: true,
        claimed_or_processed: false,
    };
    let b = Candidate { id: "b", ..a };
    let c = Candidate {
        id: "c",
        first_seen: 21,
        ..a
    };
    let d = Candidate {
        id: "d",
        first_seen: 22,
        impact: 6,
        ..a
    };
    let e = Candidate {
        id: "e",
        goal_priority: 2,
        impact: 100,
        ..a
    };
    let pool = [a, b, c, d, e];
    assert_eq!(verify_orders(ready, pool, 0), 120);
    assert_eq!(select(ready, &[Candidate { id: "0", ..c }, a]), Select("a"));

    assert_eq!(select(ready, &[]), Idle);
    for excluded in [
        Candidate {
            recommendation: "DEFER",
            ..a
        },
        Candidate {
            recommendation: "DECLINE",
            ..a
        },
        Candidate {
            recommendation: "ESCALATE",
            ..a
        },
        Candidate {
            profile_matches: false,
            ..a
        },
        Candidate {
            reproduced: false,
            ..a
        },
        Candidate {
            claimed_or_processed: true,
            ..a
        },
    ] {
        assert_eq!(select(ready, &[excluded]), Idle);
        assert_eq!(select(ready, &[excluded, b]), Select("b"));
    }
    for blocked in [
        Snapshot {
            qualified: false,
            ..ready
        },
        Snapshot {
            delegation_current: false,
            ..ready
        },
        Snapshot { now: 0, ..ready },
        Snapshot { now: 100, ..ready },
        Snapshot { now: 101, ..ready },
        Snapshot {
            intake_complete: false,
            ..ready
        },
        Snapshot {
            evidence_trusted: false,
            ..ready
        },
        Snapshot {
            remaining_orders: 0,
            ..ready
        },
        Snapshot {
            remaining: 9,
            ..ready
        },
        Snapshot {
            reservation: 0,
            ..ready
        },
    ] {
        assert_eq!(select(blocked, &pool), Held);
        let pending = Snapshot {
            activity: Unresolved,
            ..blocked
        };
        assert_eq!(select(pending, &pool), Reconcile);
    }
    let pending = Snapshot {
        activity: Unresolved,
        ..ready
    };
    assert_eq!(select(pending, &pool), Reconcile);
    for activity in [Running, Observing] {
        assert_eq!(select(Snapshot { activity, ..ready }, &pool), Wait);
    }
    println!("Autonomous selection (120 permutations) and follow-up examples passed");
}
