module MCReadiness {
  import Readiness.* from "./Readiness"
  export Readiness.*

  val ReadinessType = and {
    Set("individual", "delegation").contains(route), 1.to(2).contains(revision),
    0.to(revision).contains(checkedRevision), Set("none", "requester", "agent", "denied").contains(viewer),
    ledger.subseteq(Set("adopted", "reserved", "requested", "approved")),
    ledger.contains("reserved") == (route == "delegation" and ledger.contains("adopted")),
    ledger.contains("approved") implies ledger.contains("requested"),
    ledger.contains("requested") implies ledger.contains("adopted"),
  }

  val AccessBounded = and {
    (viewer == "denied") implies and {
      DisplayStage == "REDACTED", Status == "REDACTED", checkedRevision == 0,
      Diagnostics == Set(), Unchecked == Set(), NextAction == ("", "", ""),
      NextAt(Set(300)) == Set(),
      not(CanRequestApproval), not(CanAdmit),
    },
    Diagnostics.intersect(Set("PRIVATE_CASE", "SIGNATURE", "ORIGINAL")) == Set(),
    gitRead implies and {
      Set("requester", "agent").contains(viewer),
      Set("missing", "malformed", "collision", "held", "target", "base", "moved", "self", "scope", "unavailable")
        .forall(f => not(facts.contains(f))),
    },
  }

  val Answered = viewer == "requester" or viewer == "agent"
  val Requested = ledger.contains("requested") and not(ledger.contains("approved"))

  val EveryReason = Answered implies and {
    Diagnostics.size() == facts.size() + (if (Requested) 1 else 0),
    Diagnostics.contains("QUALIFICATION") == facts.contains("stop"),
    Diagnostics.contains("PENDING_OPERATION") == facts.contains("pending"),
    Diagnostics.contains("EXPIRED") == facts.contains("expired"),
    Diagnostics.contains("EVIDENCE_UNAVAILABLE") ==
      (facts.contains("target") or facts.contains("base") or facts.contains("unavailable")),
    Diagnostics.contains("ORDER_REQUIRED") == facts.contains("missing"),
    Diagnostics.contains("INVALID_ORDER") == facts.contains("malformed"),
    Diagnostics.contains("KEY_CONFLICT") == facts.contains("collision"),
    Diagnostics.contains("HELD") == facts.contains("held"),
    Diagnostics.contains("DEFER") == facts.contains("defer"),
    Diagnostics.contains("ESCALATE") == facts.contains("escalate"),
    Diagnostics.contains("DECLINE") == facts.contains("decline"),
    Diagnostics.contains("CONTRADICTION") == facts.contains("conflict"),
    Diagnostics.contains("FILE_NOT_ALLOWED") == facts.contains("scope"),
    Diagnostics.contains("SELF_MODIFICATION") == facts.contains("self"),
    Diagnostics.contains("BASE_MISMATCH") == facts.contains("moved"),
    Diagnostics.contains("PROFILE_MISMATCH") == facts.contains("expression"),
    Diagnostics.contains("NOT_REPRODUCED") == facts.contains("fixed"),
    Diagnostics.contains("REGRESSION") == facts.contains("regression"),
    Diagnostics.contains("BUSY") == facts.contains("busy"),
    Diagnostics.contains("SIGNATURE_PENDING") == Requested,
    Unchecked.contains("BASE_EXPRESSION") == not(gitRead),
  }

  val Approver = if (route == "delegation") "authorizer" else "maintainer"
  def Respond(s: str, code: str, who: str, event: str): bool =
    Status == s and NextAction == (code, who, event)

  val AdviceCorrect = Answered implies and {
    NextAt(Set()) == Set(),
    NextAt(Set(300)) == (if (Set("RECONCILE", "WAIT_FOR_SLOT", "FETCH").contains(NextAction._1))
      Set(300) else Set()),
    facts.contains("stop") implies Respond("BLOCKED", "STOP", "maintainer", "REQUALIFIED"),
    facts.contains("pending") and not(facts.contains("stop"))
      implies Respond("WAIT", "RECONCILE", "host", "POLL"),
    facts.contains("expired") and facts.intersect(Set("stop", "pending")) == Set()
      implies Respond("BLOCKED", "RENEW", "maintainer", "NEW_VERSION"),
    facts.intersect(Set("stop", "pending", "expired")) == Set() and
      facts.intersect(Set("base", "target", "unavailable")) != Set()
      implies Respond("UNKNOWN", "FETCH", "host", "REFRESH"),
    facts.contains("missing") implies Respond("BLOCKED", "ADD_ORDER", "requester", "ORDER_ADDED"),
    facts.contains("malformed") implies Respond("BLOCKED", "REVISE_ORDER", "requester", "ORDER_REVISED"),
    facts.contains("collision") implies Respond("BLOCKED", "CHECK_EXISTING", "requester", "NEW_VERSION"),
    facts.contains("held") implies Respond("CLOSED", "REVIEW_PREVIOUS", "maintainer", "NEW_VERSION"),
    facts.contains("defer") implies Respond("BLOCKED", "ADD_EVIDENCE", "requester", "NEW_EVIDENCE"),
    facts.contains("escalate") implies Respond("BLOCKED", "DECIDE_CONFLICT", "maintainer", "NEW_VERSION"),
    facts.contains("decline") implies Respond("CLOSED", "DECLINE", "maintainer", "NEW_EVIDENCE"),
    facts.contains("conflict") implies Respond("BLOCKED", "REVISE_AC", "requester", "ORDER_REVISED"),
    facts.contains("scope") implies Respond("BLOCKED", "REVISE_SCOPE", "requester", "ORDER_REVISED"),
    facts.contains("self") implies Respond("CLOSED", "MAINTENANCE_PR", "maintainer", "NONE"),
    facts.contains("moved") implies Respond("BLOCKED", "REBASE", "requester", "ORDER_REVISED"),
    facts.contains("expression") implies Respond("BLOCKED", "REVIEW_PROFILE", "maintainer", "REQUALIFIED"),
    (facts.contains("fixed") and route == "delegation")
      implies Respond("CLOSED", "DECLINE", "host", "NEW_EVIDENCE"),
    (facts.contains("fixed") and route == "individual")
      implies Respond("BLOCKED", "REVIEW_EXAMPLE", "requester", "NEW_EVIDENCE"),
    facts.contains("regression") implies Respond("BLOCKED", "DEFER", "maintainer", "NEW_EVIDENCE"),
    facts == Set("busy") implies Respond("WAIT", "WAIT_FOR_SLOT", "host", "RELEASE"),
    facts == Set() implies and {
      Requested implies Respond("WAIT", "REVIEW", Approver, "SIGNATURE"),
      ledger == Set() implies Respond("READY", "DECIDE", Approver, "ADOPTED"),
      ledger.contains("adopted") and not(ledger.contains("requested"))
        implies Respond("READY", "REQUEST", "host", "REQUESTED"),
      ledger.contains("approved") implies Respond("READY", "ADMIT", "host", "ADMITTED"),
    },
  }

  val StageBounded = Answered implies and {
    (DisplayStage == "ADOPTION") == (ledger == Set()),
    (DisplayStage == "APPROVAL") == (ledger.contains("adopted") and not(ledger.contains("approved"))),
    (DisplayStage == "ADMISSION") == ledger.contains("approved"),
    (Status == "READY") == (facts == Set() and not(Requested)),
    CanRequestApproval == (facts == Set() and ledger.contains("adopted") and not(ledger.contains("requested"))),
    CanAdmit == (facts == Set() and ledger.contains("approved")),
  }

  val FreshAssessment = and {
    (checkedRevision != revision) implies (not(enabled(Adopt)) and not(enabled(Request))),
    (facts != Set()) implies (not(enabled(Adopt)) and not(enabled(Request)) and not(enabled(Approve))),
  }

  temporal DiagnosisReadOnly = always(orKeep((next(viewer) != "none") implies and {
    next(route) == route, next(revision) == revision, next(facts) == facts, next(ledger) == ledger,
  }, vars))
  temporal ReadinessProgress = weakFair(Inspect, vars) implies leadsTo(viewer == "none", viewer == "requester")

  val Witness01 = Diagnostics.contains("ORDER_REQUIRED") and NextAction._1 == "ADD_ORDER"
  val Witness02 = facts == Set("base") and Status == "UNKNOWN" and not(gitRead)
  val Witness03 = viewer == "denied" and ledger.contains("approved") and not(CanAdmit)
  val Witness04 = route == "individual" and revision == 2 and CanRequestApproval
  val Witness05 = route == "delegation" and Requested and NextAction._2 == "authorizer"
  val Witness06 = Diagnostics.size() == 5 and NextAction._1 == "STOP" and Diagnostics.contains("BUSY")
  val Witness07 = revision == 2 and checkedRevision == 1 and facts == Set() and not(enabled(Adopt))
  val Witness08 = CanAdmit and gitRead and viewer == "requester"
}
