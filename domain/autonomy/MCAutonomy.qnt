module MCAutonomy {
  import Autonomy.* from "./Autonomy"
  export Autonomy.*

  val AutonomyType = and {
    Set("individual", "delegation").contains(route),
    Set("ADMITTED", "VERIFY", "HELD", "UNKNOWN", "MERGED").contains(phase),
    Set("NONE", "PREFLIGHT", "PASS", "REPAIRABLE", "PLATFORM", "REVOKED", "DENIED").contains(verdict),
    0.to(3).contains(cost), 0.to(1).contains(writes), 0.to(4).contains(polls),
    Set("WAIT", "OBSERVED", "REEVALUATE", "NO_EXPANSION", "OVERDUE", "SUSPENDED", "REVIEW").contains(outcome),
    reports.subseteq(Set("MET", "UNMET", "MISS", "LATE", "LATE_MISS")),
    (reports.contains("LATE") or reports.contains("LATE_MISS")) implies expired,
    (phase != "MERGED") implies (reports == Set() and not(expired) and outcome == "WAIT"),
  }

  val CostAfterCheck = and {
    not(checked) implies (cost == 0 and writes == 0),
    (verdict == "PREFLIGHT") implies (phase == "HELD" and cost == 0 and NextAction == "REVIEW"),
    (writes > 0) implies (cost > 0 and Set("PASS", "DENIED").contains(verdict)),
  }

  temporal RepairOnly = always(orKeep((next(cost) != cost) implies and {
    next(cost) == cost + 1, checked, next(phase) == "VERIFY",
    (cost > 0) implies (phase == "VERIFY" and verdict == "REPAIRABLE"),
  }, vars))

  temporal PendingReadOnly = always(orKeep((phase == "UNKNOWN") implies and {
    next(writes) == writes, next(cost) == cost,
    Manual implies next(polls) == polls, Query implies next(polls) == polls + 1,
    next(polls) == polls or (polls < 4 and next(polls) == polls + 1),
    Set("MERGED", "HELD", "UNKNOWN").contains(next(phase)),
  }, vars))

  val timely = reports.intersect(Set("MET", "UNMET"))
  val detected = reports.contains("MISS") or reports.contains("LATE_MISS")
  val HaltOnMiss = (detected or (route == "delegation" and timely.size() == 2))
    implies (outcome == "SUSPENDED" and NextAction == "STOP" and not(enabled(SelectAlternative)))

  val OutcomeEvidence = (phase == "MERGED" and not(detected)) implies and {
    (timely == Set("MET")) implies (outcome == "OBSERVED"),
    (timely == Set("UNMET")) implies (outcome == "REEVALUATE"),
    (timely.size() == 2 and route == "individual") implies (outcome == "REVIEW"),
    (timely == Set() and not(expired)) implies (outcome == "WAIT"),
    (timely == Set() and expired and route == "individual") implies (outcome == "NO_EXPANSION"),
    (timely == Set() and expired and route == "delegation") implies (outcome == "OVERDUE"),
  }

  val NextResponse = and {
    (verdict == "PLATFORM") implies (NextAction == "RESTORE" and not(enabled(Reserve))),
    (verdict == "REVOKED") implies (NextAction == "REAPPROVE" and not(enabled(Reserve))),
    (verdict == "REPAIRABLE" and cost < 3) implies (NextAction == "REPAIR" and enabled(Reserve)),
    (verdict == "REPAIRABLE" and cost == 3) implies (NextAction == "REVIEW" and not(enabled(Reserve))),
    (phase == "UNKNOWN") implies enabled(Manual),
    (phase == "UNKNOWN" and polls < 4) implies (NextAction == "RECONCILE" and enabled(Query)),
    (phase == "UNKNOWN" and polls == 4) implies and {
      NextAction == "MANUAL_INQUIRY", not(enabled(Query)),
    },
    (phase == "MERGED" and outcome == "WAIT") implies (NextAction == "OBSERVE" and enabled(Deadline)),
    (outcome == "OBSERVED" and route == "individual") implies (NextAction == "CLOSE"),
    (outcome == "OBSERVED" and route == "delegation") implies (NextAction == "RESELECT"),
    (outcome == "REEVALUATE" and route == "individual") implies (NextAction == "REPROPOSE"),
    (outcome == "REEVALUATE" and route == "delegation" and selection == Set())
      implies (NextAction == "COMPARE" and enabled(SelectAlternative)),
    (outcome == "NO_EXPANSION") implies (NextAction == "LIMIT_SCOPE"),
    (outcome == "OVERDUE") implies (NextAction == "PAUSE"),
  }

  val AlternativeOnly = (selection != Set()) implies and {
    route == "delegation", timely.contains("UNMET"),
    selection == Set("differentMethod", "newEvidence", "winner"),
  }

  temporal FixedOutcome = always(orKeep(and {
    next(route) == route,
    (phase == "MERGED") implies (next(phase) == "MERGED" and next(writes) == writes),
    (outcome == "SUSPENDED") implies (next(outcome) == "SUSPENDED"),
    (selection != next(selection)) implies (outcome == "REEVALUATE"),
    reports.subseteq(next(reports)),
  }, vars))

  temporal QueryProgress = weakFair(Query, vars) implies leadsTo(
    phase == "UNKNOWN", phase != "UNKNOWN" or polls == 4)
  temporal ObservationProgress = weakFair(Deadline, vars) implies
    leadsTo(phase == "MERGED" and outcome == "WAIT", outcome != "WAIT")

  val Witness01 = verdict == "PREFLIGHT" and phase == "HELD" and cost == 0
  val Witness02 = phase == "UNKNOWN" and cost == 3 and polls == 4 and enabled(Manual)
  val Witness03 = expired and reports == Set("MET", "LATE_MISS") and outcome == "SUSPENDED"
  val Witness04 = route == "delegation" and timely.size() == 2 and outcome == "SUSPENDED"
  val Witness05 = reports == Set("LATE") and outcome == "NO_EXPANSION"
  val Witness06 = reports == Set("LATE") and outcome == "OVERDUE"
  val Witness07 = route == "individual" and outcome == "REEVALUATE" and not(enabled(SelectAlternative))
  val Witness08 = outcome == "REEVALUATE" and NextAction == "REFER" and phase == "MERGED"
}
