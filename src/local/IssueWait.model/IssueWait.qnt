module IssueWait {
  // One instance with a fixed source and one distinct issue per rule.
  // A scan uses its start time. One tick is the initial retry interval.
  const N: int
  const Cap: int
  pure val Ids = 1.to(N)
  pure val Outcomes = Set("edit", "dependency", "source", "ready")
  type Evidence = { kind: str, delay: int, left: int }
  pure def Row(k: str, n: int): Evidence = { kind: k, delay: n, left: n }
  pure val Blank = Ids.mapBy(_ => Row("unread", 0))

  var facts: int -> Evidence
  var pending: int -> Evidence
  var changes: Set[int]
  var active: Set[int]
  var completed: Set[int]
  var reserved: int
  var stopped: bool
  var merged: bool
  var rejected: bool
  val vars = (facts, pending, changes, active, completed, reserved, stopped, merged, rejected)

  action init = all {
    facts' = Blank, pending' = Blank, changes' = Set(),
    active' = Set(), completed' = Set(), reserved' = 0,
    stopped' = false, merged' = false, rejected' = false,
  }

  // store.rs issue_states projects only committed evidence, even during a scan.
  def State(i: int): str =
    if (completed.contains(i)) "COMPLETED"
    else if (stopped) "SUSPENDED"
    else if (active.contains(i)) "IN_PROGRESS"
    else if (facts.get(i).kind == "unread") "UNREAD"
    else if (facts.get(i).kind == "source") "WAITING_FOR_SOURCE"
    else if (facts.get(i).kind == "dependency") "WAITING_FOR_DEPENDENCIES"
    else if (facts.get(i).kind == "edit") "WAITING_FOR_UPDATE"
    else "READY"

  // WaitingIssue::restore stops reusing an exclusion at the deadline itself.
  val Due = Ids.exclude(completed).filter(i => facts.get(i).left == 0)
  val ReadIds = Ids.filter(i => pending.get(i).kind != "unread")
  def Delay(i: int, k: str, changed: bool): int =
    if (k == "ready") 0
    else if (changed or k != facts.get(i).kind) 1
    else if (2 * facts.get(i).delay > Cap) Cap
    else 2 * facts.get(i).delay

  action keepOrders = all { active' = active, completed' = completed, reserved' = reserved }
  action keepFlags = all { stopped' = stopped, merged' = merged, rejected' = rejected }
  action keepScan = all { facts' = facts, pending' = pending, changes' = changes }

  // Content, assignment, open state and dependencies reduce to a class and a change bit.
  action Fetch(i: int, k: str, changed: bool): bool = all {
    not(stopped), active == Set(), Due.contains(i), not(ReadIds.contains(i)),
    changes' = if (changed or k != facts.get(i).kind) changes.union(Set(i)) else changes,
    pending' = pending.set(i, Row(k, Delay(i, k, changed))),
    facts' = facts, keepOrders, keepFlags,
  }

  // A failed fetch and a restart before Store::record_scan commit lose the same evidence.
  action Discard = all {
    pending != Blank, pending' = Blank, changes' = Set(),
    facts' = facts, keepOrders, keepFlags,
  }

  // Store::record_scan reserves one nonrefundable budget per order. Zero abstracts
  // the case where no issue passes the monitoring, ranking and budget gates.
  action Commit(pick: int): bool = all {
    not(stopped), active == Set(), ReadIds == Due, ReadIds != Set(),
    if (pick == 0) true else and {
      ReadIds.contains(pick), pending.get(pick).kind == "ready",
    },
    facts' = Ids.mapBy(i => if (ReadIds.contains(i)) pending.get(i) else facts.get(i)),
    pending' = Blank, changes' = Set(),
    active' = if (pick == 0) Set() else Set(pick),
    reserved' = if (pick == 0) reserved else reserved + 15,
    completed' = completed, keepFlags,
  }

  action Tick = all {
    not(stopped), pending == Blank, active == Set(),
    Ids.exists(i => facts.get(i).left > 0),
    facts' = Ids.mapBy(i => {
      val row = facts.get(i)
      row.with("left", if (row.left > 0) row.left - 1 else 0)
    }),
    pending' = pending, changes' = changes, keepOrders, keepFlags,
  }

  action Stop = all {
    not(stopped), stopped' = true, merged' = merged, rejected' = rejected,
    keepScan, keepOrders,
  }

  // Store::recheck_issue records an adverse observation and the stop in one transaction.
  action Reject = all {
    active != Set(), not(stopped), not(merged),
    rejected' = true, stopped' = true, merged' = merged, keepScan, keepOrders,
  }

  action SendMerge = all {
    active != Set(), not(stopped), not(merged),
    merged' = true, stopped' = stopped, rejected' = rejected, keepScan, keepOrders,
  }

  // A stop cannot recall a sent merge. The order stays active until settlement.
  action Settle = all {
    merged, completed' = completed.union(active), active' = Set(), merged' = false,
    reserved' = reserved, stopped' = stopped, rejected' = rejected, keepScan,
  }

  action step = any {
    {
      nondet i = Ids.oneOf()
      nondet k = Outcomes.oneOf()
      nondet changed = Set(false, true).oneOf()
      Fetch(i, k, changed)
    },
    { nondet pick = 0.to(N).oneOf()
      Commit(pick)
    },
    Discard, Tick, Stop, Reject, SendMerge, Settle,
    all { stopped, not(merged), pending == Blank, keepScan, keepOrders, keepFlags },
  }
}
