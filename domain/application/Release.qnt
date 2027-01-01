module Release {
  import Dispatch.* from "./Dispatch"

  var live: bool
  var stage: str
  var remote: str
  var issued: List[str]
  var sent: List[str]
  var confirmed: List[str]
  val Network = (live, stage, remote, issued, sent, confirmed)
  val AllVars = (Vars, Network)
  pure val Ops = ["createRef", "createPR", "publishStatus", "merge"]

  action ReleaseInit = all {
    DispatchInit, live' = true, stage' = "IDLE", remote' = "NONE",
    issued' = [], sent' = [], confirmed' = [],
  }

  action keepNetwork = all {
    live' = live, stage' = stage, remote' = remote,
    issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  // Once handed off, only Record may confirm the merge.
  action Local = all {
    if (phase == "HANDED_OFF") any { Read, SubmitAny } else DispatchNext,
    keepNetwork,
  }

  action Prepare = all {
    phase == "HANDED_OFF", live, stage == "IDLE", confirmed.length() < Ops.length(),
    stage' = "PREPARED",
    Read, live' = live, remote' = remote, issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  // Restoring the inputs cannot revive the order after loss of authorization.
  action Revoke = all {
    Set("HANDED_OFF", "MERGED").union(Outcomes).contains(phase), live,
    live' = false,
    Read, stage' = stage, remote' = remote, issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  action Claim = all {
    stage == "PREPARED", live,
    issued' = issued.append(Ops.nth(confirmed.length())), stage' = "CLAIMED",
    Read, live' = live, remote' = remote, sent' = sent, confirmed' = confirmed,
  }

  action Transmit = all {
    stage == "CLAIMED", live,
    sent' = sent.append(Ops.nth(confirmed.length())), stage' = "FLIGHT", remote' = "PENDING",
    Read, live' = live, issued' = issued, confirmed' = confirmed,
  }

  // Losing a local reply cannot cancel a request already in flight.
  action Uncertain = all {
    Set("CLAIMED", "FLIGHT").contains(stage),
    stage' = "UNKNOWN",
    Read, live' = live, remote' = remote, issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  action Resolve = {
    nondet result = Set("APPLIED", "DENIED", "CONFLICT", "DROPPED").oneOf()
    all {
      remote == "PENDING", remote' = result,
      Read, live' = live, stage' = stage, issued' = issued, sent' = sent, confirmed' = confirmed,
    }
  }

  // APPLIED requires fresh R10 evidence. An HTTP success alone cannot supply it.
  action Record = all {
    Set("FLIGHT", "UNKNOWN").contains(stage), remote == "APPLIED",
    confirmed' = confirmed.append(Ops.nth(confirmed.length())),
    if (confirmed.length() + 1 == Ops.length()) Confirm(attempt, true) else Read,
    stage' = "IDLE", remote' = "NONE",
    live' = live, issued' = issued, sent' = sent,
  }

  action Stop = all {
    Set("FLIGHT", "UNKNOWN").contains(stage), Set("DENIED", "CONFLICT").contains(remote),
    stage' = if (remote == "DENIED") "HELD" else "INCIDENT",
    live' = if (remote == "CONFLICT") false else live,
    Read, remote' = remote, issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  // A conflicting witness does not prove that this worker sent the request.
  action DetectConflict = all {
    remote == "NONE", Set("IDLE", "PREPARED", "CLAIMED", "UNKNOWN").contains(stage),
    if (phase == "HANDED_OFF") Read else Expire,
    stage' = "INCIDENT", live' = false, remote' = "CONFLICT",
    issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  action Fenced = all {
    not(live), phase == "HANDED_OFF", Set("IDLE", "PREPARED").contains(stage),
    stage' = "HELD",
    Read, live' = live, remote' = remote, issued' = issued, sent' = sent, confirmed' = confirmed,
  }

  action ReleaseNext = any {
    Local, Prepare, Revoke, Claim, Transmit, Uncertain, Resolve, Record, Stop, DetectConflict, Fenced,
  }
}
