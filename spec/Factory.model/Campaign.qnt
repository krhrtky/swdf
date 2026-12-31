module Campaign {
  pure val Reservation = 15
  pure val TrialCost = 5
  pure val Limit = 4
  pure val Impact = Map("list" -> 12, "search" -> 5, "third" -> 3, "fourth" -> 2, "fifth" -> 1)
  pure val A39 = Set("list", "search")
  pure val Commits = ["B", "M1", "M2", "M3", "M4"]

  var ledger: {
    grant: bool, stopped: bool, due: bool, budget: int, available: Set[str],
    phase: str, current: str, jobs: List[str], bases: List[str], head: str,
    reserved: int, spent: int, charges: Set[(str,int)], trial: int,
    sent: List[str], merged: List[str], observed: Set[str]
  }

  action Open(signed: bool, budget: int, jobs: Set[str]): bool = {
    ledger' = {
      grant: signed, stopped: false, due: true, budget: budget, available: jobs,
      phase: "READY", current: "", jobs: [], bases: [], head: "B",
      reserved: 0, spent: 0, charges: Set(), trial: 0,
      sent: [], merged: [], observed: Set()
    }
  }
  action init = Open(true, 60, A39)

  val count = ledger.jobs.length()
  val active = ledger.current != ""
  val live = ledger.grant and not(ledger.stopped)
  val pending = ledger.available.exclude(ledger.observed).exclude(Set(ledger.current))
  val decision =
    if (ledger.phase == "UNKNOWN") "RECONCILE"
    else if (not(live) or count >= Limit or ledger.reserved + Reservation > ledger.budget) "HELD"
    else if (active) "WAIT"
    else if (pending == Set()) "IDLE"
    else "SELECT"

  action Tick = all { not(ledger.due), ledger' = ledger.with("due", true) }
  action Stop = ledger' = ledger.with("stopped", true)
  action Restart = ledger' = ledger
  action Inspect = all {
    ledger.due, decision != "SELECT",
    ledger' = ledger.with("due", false),
  }
  action Reserve(id: str): bool = all {
    ledger.due, decision == "SELECT", pending.contains(id),
    pending.forall(other => Impact.get(id) >= Impact.get(other)),
    ledger' = ledger.with("due", false).with("phase", "RESERVED").with("current", id)
      .with("jobs", ledger.jobs.append(id)).with("bases", ledger.bases.append(ledger.head))
      .with("reserved", ledger.reserved + Reservation).with("trial", 0),
  }
  action Authorize(signer: str, id: str, base: str): bool = all {
    live, ledger.phase == "RESERVED", signer == "authorizer",
    id == ledger.current, base == ledger.head,
    ledger' = ledger.with("phase", "AUTHORIZED"),
  }
  action Charge(a: int): bool = all {
    live, ledger.phase == "AUTHORIZED", a == ledger.trial + 1, a <= 3,
    not(ledger.charges.contains((ledger.current, a))),
    ledger' = ledger.with("trial", a).with("phase", "VERIFY")
      .with("spent", ledger.spent + TrialCost)
      .with("charges", ledger.charges.union(Set((ledger.current, a)))),
  }
  action Repair = all {
    live, ledger.phase == "VERIFY", ledger.trial < 3,
    ledger' = ledger.with("phase", "AUTHORIZED"),
  }
  action Submit(verified: bool): bool = all {
    live, ledger.phase == "VERIFY", verified,
    ledger' = ledger.with("phase", "UNKNOWN").with("sent", ledger.sent.append(ledger.current)),
  }
  action Confirm = all {
    ledger.phase == "UNKNOWN",
    ledger' = ledger.with("phase", "MERGED").with("head", Commits.nth(count))
      .with("merged", ledger.merged.append(Commits.nth(count))),
  }
  action Observe(commit: str): bool = all {
    ledger.phase == "MERGED", commit == ledger.head,
    ledger' = ledger.with("phase", "READY").with("current", "").with("due", false)
      .with("observed", ledger.observed.union(Set(ledger.current))),
  }

  val Accounting = and {
    count <= 4, ledger.reserved == 15 * count, ledger.reserved <= ledger.budget,
    ledger.spent == 5 * ledger.charges.size(), ledger.spent <= ledger.reserved,
    ledger.charges.forall(c => ledger.jobs.indices().exists(i => ledger.jobs.nth(i) == c._1)
      and 1.to(3).contains(c._2)),
  }
  val Sequential = and {
    count == ledger.observed.size() + (if (active) 1 else 0),
    ledger.jobs.indices().map(i => ledger.jobs.nth(i)).size() == count,
    ledger.bases.length() == count,
    ledger.bases.indices().forall(i =>
      ledger.bases.nth(i) == (if (i == 0) "B" else ledger.merged.nth(i - 1))),
    ledger.sent.length() == ledger.merged.length() + (if (ledger.phase == "UNKNOWN") 1 else 0),
    ledger.merged.length() == ledger.observed.size() + (if (ledger.phase == "MERGED") 1 else 0),
    ledger.sent.indices().forall(i => ledger.sent.nth(i) == ledger.jobs.nth(i)),
  }
  val Safe = Accounting and Sequential

  action step = any {
    Tick, Inspect, Restart, Stop,
    { nondet id = ledger.available.oneOf()
      Reserve(id)
    },
    Authorize("authorizer", ledger.current, ledger.head),
    Charge(ledger.trial + 1), Repair, Submit(true), Confirm, Observe(ledger.head),
  }

  run first = init.then(Reserve("list"))
  run charged = first.then(Authorize("authorizer","list","B")).then(Charge(1))
  run sent = charged.then(Submit(true))
  run merged = sent.then(Confirm)
  run complete = merged.then(Observe("M1"))

  run a39Test = complete.then(Tick).then(Reserve("search"))
    .then(Authorize("authorizer","search","M1")).then(Charge(1))
    .then(Submit(true)).then(Confirm).then(Observe("M2")).then(Tick).then(Inspect)
    .expect(and {
      Safe, decision == "IDLE", ledger.jobs == ["list","search"],
      ledger.bases == ["B","M1"], ledger.merged == ["M1","M2"],
      count == 2, ledger.reserved == 30, ledger.spent == 10,
    })
  run rankingTest = init.then(Reserve("search").fail())
  run scheduledTest = complete.then(Reserve("search").fail())
  run unsignedTest = Open(false, 60, A39).expect(decision == "HELD")
    .then(Reserve("list").fail())
  run selfApprovalTest = first.then(Authorize("selector","list","B").fail())
  run wrongOrderTest = first.then(Authorize("authorizer","search","B").fail())
  run staleBaseTest = complete.then(Tick).then(Reserve("search"))
    .then(Authorize("authorizer","search","B").fail())
  run awaitingApprovalTest = first.then(Charge(1).fail())
  run replayTest = charged.then(Restart).then(Repair)
    .expect(Safe and ledger.reserved == 15 and ledger.spent == 5).then(Charge(1).fail())
  run retriesTest = charged.then(Repair).then(Charge(2)).then(Repair).then(Charge(3))
    .expect(Safe and ledger.spent == 15 and ledger.reserved == 15).then(Repair.fail())
  run incompleteTest = charged.then(Submit(false).fail())
  run cancelReservationTest = init.expect(decision == "SELECT").then(Stop).then(Restart)
    .expect(decision == "HELD" and ledger.reserved == 0).then(Reserve("list").fail())
  run cancelChargeTest = first.then(Authorize("authorizer","list","B")).then(Stop)
    .expect(ledger.spent == 0).then(Charge(1).fail())
  run cancelApprovalTest = first.then(Stop).then(Restart).then(Authorize("authorizer","list","B").fail())
  run cancelSubmitTest = charged.then(Stop).then(Restart).then(Submit(true).fail())
  run pendingTest = sent.then(Restart).then(Tick)
    .expect(Safe and decision == "RECONCILE").then(Reserve("search").fail())
  run noResendTest = sent.then(Restart).then(Submit(true).fail())
  run awaitingObservationTest = merged.then(Tick)
    .expect(Safe and decision == "WAIT").then(Reserve("search").fail())
  run wrongObservationTest = merged.then(Observe("B").fail())
  run lateConfirmationTest = sent.then(Stop).then(Tick).then(Inspect)
    .expect(decision == "RECONCILE").then(Confirm).expect(decision == "HELD")
    .then(Observe("M1")).then(Restart).then(Tick)
    .expect(Safe and decision == "HELD" and ledger.observed == Set("list"))
    .then(Reserve("search").fail())

  run exactBudgetTest = Open(true, 15, A39).then(Reserve("list"))
    .then(Restart).expect(Safe and ledger.reserved == 15).then(Authorize("authorizer","list","B"))
    .then(Charge(1)).then(Submit(true)).expect(decision == "RECONCILE")
    .then(Confirm).then(Observe("M1")).then(Tick).expect(decision == "HELD")
    .then(Reserve("search").fail())
  run unusedReservationTest = Open(true, 29, A39).then(Reserve("list"))
    .then(Authorize("authorizer","list","B")).then(Charge(1)).then(Submit(true))
    .then(Confirm).then(Observe("M1")).then(Restart).then(Tick)
    .expect(Safe and ledger.spent == 5 and ledger.reserved == 15 and decision == "HELD")
    .then(Reserve("search").fail())
  run insufficientBudgetTest = Open(true, 14, A39).then(Reserve("list").fail())
  run orderLimitTest = Open(true, 90, Impact.keys())
    .then(Reserve("list")).then(Authorize("authorizer","list","B")).then(Charge(1))
    .then(Submit(true)).then(Confirm).then(Observe("M1")).then(Tick)
    .then(Reserve("search")).then(Authorize("authorizer","search","M1")).then(Charge(1))
    .then(Submit(true)).then(Confirm).then(Observe("M2")).then(Tick)
    .then(Reserve("third")).then(Authorize("authorizer","third","M2")).then(Charge(1))
    .then(Submit(true)).then(Confirm).then(Observe("M3")).then(Tick)
    .then(Reserve("fourth")).then(Authorize("authorizer","fourth","M3")).then(Charge(1))
    .then(Submit(true)).then(Confirm).then(Observe("M4")).then(Tick)
    .expect(Safe and decision == "HELD" and ledger.reserved == 60 and ledger.spent == 20)
    .then(Reserve("fifth").fail())
}
