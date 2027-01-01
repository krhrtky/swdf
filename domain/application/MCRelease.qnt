module ReleaseSpec {
  import DispatchSpec.* from "./MCDispatch"
  import Release.* from "./Release"
  export DispatchSpec.*
  export Release.*

  val ReleaseState = (phase, attempt, proof, handoffs, merge, live, stage, remote, issued, sent, confirmed)
  pure val Required = ["createRef", "createPR", "publishStatus", "merge"]
  pure def Prefix(a: List[str], b: List[str]): bool =
    a.length() <= b.length() and a == b.slice(0, a.length())

  val Ordered = and {
    Prefix(issued, Required), Prefix(sent, issued), Prefix(confirmed, sent),
    issued.length() <= confirmed.length() + 1,
    (issued.length() > 0) implies and {
      handoffs == 1, proof.version == attempt, proof.complete, proof.result == "PASS",
    },
  }

  val Applied = and {
    Integrated == (confirmed == Required),
    (confirmed == Required) implies (merge.verified and merge.version == attempt),
  }

  temporal Authorized = always(orKeep(and {
    Prefix(issued, next(issued)), Prefix(sent, next(sent)), Prefix(confirmed, next(confirmed)),
    not(live) implies not(next(live)),
    (next(issued) != issued) implies and {
      live, stage == "PREPARED", phase == "HANDED_OFF", issued == confirmed,
      next(issued).length() == issued.length() + 1, next(sent) == sent, next(confirmed) == confirmed,
    },
    (next(sent) != sent) implies and {
      live, stage == "CLAIMED", next(sent) == issued, next(issued) == issued, next(confirmed) == confirmed,
    },
    (next(confirmed) != confirmed) implies and {
      remote == "APPLIED", next(confirmed) == sent, next(issued) == issued, next(sent) == sent,
    },
  }, ReleaseState))

  temporal NoResend = always(orKeep(and {
    (stage == "UNKNOWN") implies and {
      next(issued) == issued, next(sent) == sent,
      not(Set("APPLIED", "DENIED", "CONFLICT").contains(remote)) implies
        (next(stage) == stage or next(stage) == "INCIDENT"),
    },
    Set("HELD", "INCIDENT").contains(stage) implies and {
      next(stage) == stage, next(issued) == issued, next(sent) == sent, next(confirmed) == confirmed,
    },
    (next(stage) == "INCIDENT") implies and {
      Set("NONE", "CONFLICT").contains(remote), next(remote) == "CONFLICT", not(next(live)),
      next(issued) == issued, next(sent) == sent, next(confirmed) == confirmed,
    },
    (remote == "NONE" and next(remote) == "CONFLICT") implies next(stage) == "INCIDENT",
    (next(stage) == "HELD") implies (remote == "DENIED" or (remote == "NONE" and not(live))),
    (Set("FLIGHT", "UNKNOWN").contains(stage) and not(Set("FLIGHT", "UNKNOWN").contains(next(stage))))
      implies or {
        next(remote) == "CONFLICT" and next(stage) == "INCIDENT",
        remote == "DENIED" and next(stage) == "HELD",
        remote == "APPLIED" and next(stage) == "IDLE" and next(confirmed) == sent,
      },
  }, ReleaseState))
}

module MCRelease {
  import ReleaseSpec.*
  export ReleaseSpec.*

  action init = ReleaseInit
  action step = ReleaseNext

  val NoSuccess = not(phase == "OBSERVED" and attempt == 2 and live and confirmed.length() == 4)
  val NoLostMerge = not(and {
    stage == "UNKNOWN", not(live), remote == "APPLIED", sent.length() == 4, confirmed.length() == 3,
  })
  val NoUnsent = not(stage == "UNKNOWN" and issued.length() == 1 and sent.length() == 0)
  val NoIncident = not(stage == "INCIDENT" and sent.length() == 4)
  temporal NoLateMerge = always(orKeep(not(and {
    stage == "UNKNOWN", not(live), next(phase) == "MERGED", phase != "MERGED",
  }), AllVars))

  // Restrict step so the scenario cannot introduce a recovery path absent from the protocol.
  temporal Follow(cut: int): bool = all {
    step,
    orKeep(
      if (phase == "EMPTY") all { Submit(1, 1, true), keepNetwork }
      else if (phase == "READY") all { Start, keepNetwork }
      else if (phase == "CHECKING") all { Decide(1, "PASS", true), keepNetwork }
      else if (phase == "MERGED") all { Read, keepNetwork }
      else if (phase == "HANDED_OFF" and stage == "IDLE") Prepare
      else if (stage == "PREPARED") Claim
      else if (stage == "CLAIMED") Transmit
      else if (remote == "PENDING") all { Resolve, next(remote) == "APPLIED" }
      else if (stage == "FLIGHT" and remote == "APPLIED" and sent.length() == cut) Uncertain
      else Record,
      AllVars),
  }
  temporal Direct = Follow(0)
  temporal AfterRef = Follow(1)
  temporal AfterPR = Follow(2)
  temporal AfterStatus = Follow(3)
  temporal AfterMerge = Follow(4)

  val NoExpectedResult = not(and {
    Row == ("MERGED", 1, 1, { version: 1, result: "PASS", complete: true },
      1, { version: 1, verified: true }, 0),
    Network == (true, "IDLE", "NONE", Required, Required, Required),
  })
}
