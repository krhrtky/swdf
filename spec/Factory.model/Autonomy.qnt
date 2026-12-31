module Autonomy {
  // Each reservation costs one unit. Factory checks the proof behind PASS and the
  // actual writes. Only the merge with an ambiguous response is represented here.
  var route: str
  var phase: str
  var checked: bool
  var cost: int
  var verdict: str
  var writes: int
  var polls: int
  var expired: bool
  var reports: Set[str]
  var outcome: str
  var selection: Set[str]

  val vars = (route, phase, checked, cost, verdict, writes, polls, expired, reports, outcome, selection)

  action init = {
    nondet source = Set("individual", "delegation").oneOf()
    all {
      route' = source, phase' = "ADMITTED", checked' = false, cost' = 0,
      verdict' = "NONE", writes' = 0, polls' = 0,
      expired' = false, reports' = Set(), outcome' = "WAIT", selection' = Set(),
    }
  }

  action keepJob = all {
    route' = route, phase' = phase, checked' = checked, cost' = cost,
    verdict' = verdict, writes' = writes, polls' = polls,
  }

  action keepTracking = all {
    expired' = expired, reports' = reports, outcome' = outcome, selection' = selection,
  }

  action Preflight = {
    nondet ok = Set(true, false).oneOf()
    all {
      phase == "ADMITTED", not(checked),
      phase' = if (ok) "ADMITTED" else "HELD",
      checked' = ok, verdict' = if (ok) "NONE" else "PREFLIGHT",
      route' = route, cost' = cost, writes' = writes, polls' = polls, keepTracking,
    }
  }

  action Reserve = all {
    (phase == "ADMITTED" and checked) or (phase == "VERIFY" and verdict == "REPAIRABLE"),
    cost < 3,
    phase' = "VERIFY", cost' = cost + 1, verdict' = "NONE",
    route' = route, checked' = checked, writes' = writes, polls' = polls, keepTracking,
  }

  action Verify = {
    nondet result = Set("PASS", "REPAIRABLE", "PLATFORM", "REVOKED").oneOf()
    all {
      phase == "VERIFY", verdict == "NONE", verdict' = result,
      phase' = phase, route' = route, checked' = checked, cost' = cost,
      writes' = writes, polls' = polls, keepTracking,
    }
  }

  action Hold = all {
    phase == "VERIFY",
    Set("PLATFORM", "REVOKED").contains(verdict) or (verdict == "REPAIRABLE" and cost == 3),
    phase' = "HELD", verdict' = verdict, route' = route, checked' = checked,
    cost' = cost, writes' = writes, polls' = polls, keepTracking,
  }

  action SubmitMerge = all {
    phase == "VERIFY", verdict == "PASS",
    phase' = "UNKNOWN", writes' = writes + 1, polls' = polls,
    verdict' = verdict, route' = route, checked' = checked, cost' = cost, keepTracking,
  }

  action Lookup(count: int): bool = {
    nondet response = Set("MERGED", "HELD", "UNKNOWN").oneOf()
    all {
      phase == "UNKNOWN", polls' = count, phase' = response,
      verdict' = if (response == "HELD") "DENIED" else verdict,
      writes' = writes, route' = route, checked' = checked, cost' = cost,
      outcome' = "WAIT", expired' = expired, reports' = reports, selection' = selection,
    }
  }

  // R11 bounds automatic inquiries. Manual reads cannot renew the automatic budget.
  action Query = all { polls < 4, Lookup(polls + 1) }
  action Manual = all { polls == 4, Lookup(polls) }

  // Time is relative to the observation deadline. A late ordinary report is
  // retained without allowing it to reopen a missed deadline.
  action Deadline = all {
    phase == "MERGED", not(expired), expired' = true,
    outcome' = if (outcome != "WAIT") outcome
      else if (route == "individual") "NO_EXPANSION" else "OVERDUE",
    reports' = reports, selection' = selection, keepJob,
  }

  action Report = {
    nondet result = Set("MET", "UNMET", "MISS").oneOf()
    val entry = if (not(expired)) result else if (result == "MISS") "LATE_MISS" else "LATE"
    all {
      phase == "MERGED", not(reports.contains(entry)),
      reports' = reports.union(Set(entry)),
      outcome' = if (result == "MISS" or outcome == "SUSPENDED") "SUSPENDED"
        else if (entry == "LATE") outcome
        else if (outcome != "WAIT") (if (route == "delegation") "SUSPENDED" else "REVIEW")
        else if (entry == "MET") "OBSERVED" else "REEVALUATE",
      expired' = expired, selection' = selection, keepJob,
    }
  }

  // The old K remains merged. This event refers to a different K and conveys
  // no permission to execute it or to change the approved goal.
  action SelectAlternative = {
    nondet proof = Set("newEvidence", "differentMethod", "winner").powerset().oneOf()
    all {
      route == "delegation", outcome == "REEVALUATE", selection == Set(),
      proof.contains("newEvidence"), proof.contains("differentMethod"), proof.contains("winner"),
      selection' = proof, expired' = expired, reports' = reports, outcome' = outcome, keepJob,
    }
  }

  val NextAction =
    if (outcome == "SUSPENDED") "STOP"
    else if (phase == "UNKNOWN") (if (polls < 4) "RECONCILE" else "MANUAL_INQUIRY")
    else if (verdict == "PLATFORM") "RESTORE"
    else if (verdict == "REVOKED") "REAPPROVE"
    else if (phase == "HELD") "REVIEW"
    else if (verdict == "REPAIRABLE") (if (cost < 3) "REPAIR" else "REVIEW")
    else if (phase != "MERGED") "CONTINUE"
    else if (outcome == "WAIT") "OBSERVE"
    else if (outcome == "OBSERVED") (if (route == "delegation") "RESELECT" else "CLOSE")
    else if (outcome == "REEVALUATE")
      (if (route == "individual") "REPROPOSE" else if (selection == Set()) "COMPARE" else "REFER")
    else if (outcome == "OVERDUE") "PAUSE"
    else if (outcome == "NO_EXPANSION") "LIMIT_SCOPE"
    else "REVIEW"

  action step = any {
    Preflight, Reserve, Verify, Hold, SubmitMerge, Query, Manual,
    Deadline, Report, SelectAlternative,
    all { Set("MERGED", "HELD").contains(phase), keepTracking, keepJob },
  }
}
