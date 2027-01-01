module Readiness {
  // One proposal, up to two revisions. Each initial draft has at most one issue.
  // Later faults can coincide. The ledger abstracts protected records and budgets.
  var route: str
  var revision: int
  var facts: Set[str]
  var ledger: Set[str]
  var viewer: str
  var gitRead: bool
  var checkedRevision: int

  val vars = (route, revision, facts, ledger, viewer, gitRead, checkedRevision)

  pure val DraftDefects = Set("missing", "malformed", "conflict", "scope", "self", "target", "base",
    "moved", "expression", "fixed", "regression", "collision", "held", "defer", "escalate", "decline")
  action init = {
    nondet source = Set("individual", "delegation").oneOf()
    nondet defects = DraftDefects.map(d => Set(d)).union(Set(Set())).oneOf()
    all {
      source == "delegation" or defects.intersect(Set("fixed", "regression")) == Set(),
      route' = source, revision' = 1, facts' = defects, ledger' = Set(),
      viewer' = "none", gitRead' = false, checkedRevision' = 0,
    }
  }

  val Stage =
    if (ledger.contains("approved")) "ADMISSION"
    else if (ledger.contains("adopted")) "APPROVAL"
    else "ADOPTION"

  val MayInspect = facts.intersect(Set("missing", "malformed", "collision", "held", "self", "scope",
    "target", "base", "moved", "unavailable")) == Set()

  pure def reason(f: str): str =
    if (f == "stop") "QUALIFICATION"
    else if (f == "pending") "PENDING_OPERATION"
    else if (f == "expired") "EXPIRED"
    else if (f == "missing") "ORDER_REQUIRED"
    else if (f == "malformed") "INVALID_ORDER"
    else if (f == "collision") "KEY_CONFLICT"
    else if (f == "held") "HELD"
    else if (f == "defer") "DEFER"
    else if (f == "escalate") "ESCALATE"
    else if (f == "decline") "DECLINE"
    else if (f == "conflict") "CONTRADICTION"
    else if (f == "scope") "FILE_NOT_ALLOWED"
    else if (f == "self") "SELF_MODIFICATION"
    else if (f == "moved") "BASE_MISMATCH"
    else if (f == "expression") "PROFILE_MISMATCH"
    else if (f == "fixed") "NOT_REPRODUCED"
    else if (f == "regression") "REGRESSION"
    else if (f == "busy") "BUSY"
    else "EVIDENCE_UNAVAILABLE"

  val Waiting = ledger.contains("requested") and not(ledger.contains("approved"))
  val Reasons = facts.map(f => reason(f)).union(if (Waiting) Set("SIGNATURE_PENDING") else Set())
  val Signer = if (route == "individual") "maintainer" else "authorizer"

  val Decision =
    if (Reasons.contains("QUALIFICATION")) ("BLOCKED", "STOP", "maintainer", "REQUALIFIED")
    else if (Reasons.contains("PENDING_OPERATION")) ("WAIT", "RECONCILE", "host", "POLL")
    else if (Reasons.contains("EXPIRED")) ("BLOCKED", "RENEW", "maintainer", "NEW_VERSION")
    else if (Reasons.contains("EVIDENCE_UNAVAILABLE")) ("UNKNOWN", "FETCH", "host", "REFRESH")
    else if (Reasons.contains("ORDER_REQUIRED")) ("BLOCKED", "ADD_ORDER", "requester", "ORDER_ADDED")
    else if (Reasons.contains("INVALID_ORDER")) ("BLOCKED", "REVISE_ORDER", "requester", "ORDER_REVISED")
    else if (Reasons.contains("KEY_CONFLICT")) ("BLOCKED", "CHECK_EXISTING", "requester", "NEW_VERSION")
    else if (Reasons.contains("HELD")) ("CLOSED", "REVIEW_PREVIOUS", "maintainer", "NEW_VERSION")
    else if (Reasons.contains("DEFER")) ("BLOCKED", "ADD_EVIDENCE", "requester", "NEW_EVIDENCE")
    else if (Reasons.contains("ESCALATE")) ("BLOCKED", "DECIDE_CONFLICT", "maintainer", "NEW_VERSION")
    else if (Reasons.contains("DECLINE")) ("CLOSED", "DECLINE", "maintainer", "NEW_EVIDENCE")
    else if (Reasons.contains("CONTRADICTION")) ("BLOCKED", "REVISE_AC", "requester", "ORDER_REVISED")
    else if (Reasons.contains("FILE_NOT_ALLOWED")) ("BLOCKED", "REVISE_SCOPE", "requester", "ORDER_REVISED")
    else if (Reasons.contains("SELF_MODIFICATION")) ("CLOSED", "MAINTENANCE_PR", "maintainer", "NONE")
    else if (Reasons.contains("BASE_MISMATCH")) ("BLOCKED", "REBASE", "requester", "ORDER_REVISED")
    else if (Reasons.contains("PROFILE_MISMATCH")) ("BLOCKED", "REVIEW_PROFILE", "maintainer", "REQUALIFIED")
    else if (Reasons.contains("NOT_REPRODUCED"))
      (if (route == "individual") ("BLOCKED", "REVIEW_EXAMPLE", "requester", "NEW_EVIDENCE")
       else ("CLOSED", "DECLINE", "host", "NEW_EVIDENCE"))
    else if (Reasons.contains("REGRESSION")) ("BLOCKED", "DEFER", "maintainer", "NEW_EVIDENCE")
    else if (Reasons.contains("BUSY")) ("WAIT", "WAIT_FOR_SLOT", "host", "RELEASE")
    else if (Reasons.contains("SIGNATURE_PENDING")) ("WAIT", "REVIEW", Signer, "SIGNATURE")
    else if (Stage == "ADOPTION") ("READY", "DECIDE", Signer, "ADOPTED")
    else if (Stage == "APPROVAL") ("READY", "REQUEST", "host", "REQUESTED")
    else ("READY", "ADMIT", "host", "ADMITTED")

  val Visible = Set("requester", "agent").contains(viewer)
  val Status = if (Visible) Decision._1 else "REDACTED"
  val DisplayStage = if (Visible) Stage else "REDACTED"
  val NextAction = if (Visible) (Decision._2, Decision._3, Decision._4) else ("", "", "")
  def NextAt(schedule: Set[int]): Set[int] =
    if (Set("POLL", "RELEASE", "REFRESH").contains(NextAction._3)) schedule else Set()
  val Evidence = Reasons.union(Set("PRIVATE_CASE", "SIGNATURE", "ORIGINAL"))
  val Diagnostics = if (Visible) Evidence.intersect(Reasons) else Set()
  val Unchecked = if (Visible and not(gitRead)) Set("BASE_EXPRESSION") else Set()
  val CanRequestApproval = DisplayStage == "APPROVAL" and Status == "READY"
  val CanAdmit = DisplayStage == "ADMISSION" and Status == "READY"

  action Diagnose(audience: str): bool = all {
    viewer' = audience, gitRead' = (audience != "denied" and MayInspect),
    checkedRevision' = if (audience != "denied" and Decision._1 == "READY") revision else 0,
    route' = route, revision' = revision, facts' = facts,
    ledger' = ledger,
  }

  action Inspect = Diagnose("requester")

  // A host rereads authoritative facts before acting on a previous READY response.
  val Current = checkedRevision == revision and facts == Set()
  action Record(items: Set[str]): bool = all {
    ledger' = ledger.union(items), viewer' = "none", gitRead' = false, checkedRevision' = 0,
    route' = route, facts' = facts, revision' = revision,
  }

  action Adopt = all {
    Stage == "ADOPTION", Current,
    Record(if (route == "delegation") Set("reserved", "adopted") else Set("adopted")),
  }
  action Request = all {
    Stage == "APPROVAL", not(Waiting), Current, Record(Set("requested")),
  }
  action Approve = all { Waiting, facts == Set(), Record(Set("approved")) }

  // The earlier response remains in the caller's hands after the underlying facts change.
  action Change(nextFacts: Set[str], retained: Set[str]): bool = all {
    revision == 1, revision' = 2, facts' = nextFacts, ledger' = retained,
    route' = route, viewer' = "none", gitRead' = false, checkedRevision' = checkedRevision,
  }

  action Revise = all { Stage == "ADOPTION", Change(Set(), Set()) }
  action Invalidate = {
    val options = Set("stop", "pending", "expired", "unavailable")
      .union(if (Stage == "ADMISSION") Set("busy") else Set())
    nondet failed = options.powerset().oneOf()
    all { facts == Set(), failed != Set(), Change(failed, ledger) }
  }

  action ReproductionFailed = {
    nondet finding = Set("fixed", "regression").oneOf()
    all {
      route == "individual", Stage == "APPROVAL", not(Waiting),
      Change(Set(finding), ledger),
    }
  }

  action step = any {
    Inspect, Diagnose("denied"), Diagnose("agent"), Revise, Invalidate,
    Adopt, ReproductionFailed, Request, Approve,
  }
}
