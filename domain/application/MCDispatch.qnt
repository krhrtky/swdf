module DispatchSpec {
  import Dispatch.* from "./Dispatch"
  export Dispatch.*

  pure val FinalOutcomes = Set("OBSERVED", "UNMET", "INCONCLUSIVE", "REVIEW")
  val Integrated = FinalOutcomes.contains(phase) or phase == "MERGED"
  val Delivered = Integrated or phase == "HANDED_OFF"

  val Bounded = and {
    FinalOutcomes.union(Set("EMPTY", "READY", "CHECKING", "HELD", "HANDED_OFF", "MERGED")).contains(phase),
    0.to(3).contains(attempt),
    (phase == "EMPTY") == (digest == 0),
    (phase != "EMPTY") implies Set(1, 2).contains(digest),
    (phase == "READY") implies (attempt < 3),
    (phase == "CHECKING") implies (attempt > 0),
  }

  temporal Approval = always(orKeep((phase == "EMPTY" and next(phase) != "EMPTY") implies and {
    next(input.client) != 0, next(input.approved), next(input.reply) == "NEW",
    next(digest) == next(input.requested),
    next(phase) == "READY", next(attempt) == 0, next(handoffs) == 0,
  }, Vars))

  temporal Idempotent = always(orKeep(and {
    (digest != 0) implies (next(digest) == digest),
    (next(input.client) != 0) implies
      (if (digest == 0)
        (if (next(input.approved)) next(phase) == "READY"
         else (next(input.reply) == "REFUSED" and next(Row) == Row))
       else and {
         next(Row) == Row,
         next(input.reply) == (if (next(input.requested) == digest) "EXISTING" else "KEY_CONFLICT"),
       }),
  }, Vars))

  temporal Trial = always(orKeep(
    if (next(attempt) != attempt) and {
      phase == "READY", next(phase) == "CHECKING", next(attempt) == attempt + 1,
    } else (next(phase) == "CHECKING") implies (phase == "CHECKING"),
    Vars))

  val Once = handoffs == (if (Delivered) 1 else 0)
  val CurrentProof = Delivered implies and {
    attempt > 0, proof.version == attempt, proof.result == "PASS", proof.complete,
  }

  temporal Decision = always(orKeep((phase == "CHECKING" and next(phase) != phase) implies
    (if (not(next(proof.complete)) or next(proof.version) != attempt) next(phase) == "HELD"
     else if (next(proof.result) == "PASS") next(phase) == "HANDED_OFF"
     else if (next(proof.result) == "FAIL" and attempt < 3) next(phase) == "READY"
     else next(phase) == "HELD"), Vars))

  val MergeEvidence = if (Integrated) merge.verified and merge.version == attempt
                      else not(merge.verified) and merge.version == 0
  val Version = if (FinalOutcomes.contains(phase)) observed == attempt and observed > 0
                else observed == 0
  temporal Order = always(orKeep(and {
    (next(handoffs) > handoffs) implies (phase == "CHECKING" and next(phase) == "HANDED_OFF"),
    (next(merge.verified) and not(merge.verified)) implies
      (phase == "HANDED_OFF" and next(phase) == "MERGED"),
    (next(observed) > observed) implies (phase == "MERGED" and FinalOutcomes.contains(next(phase))),
    (phase == "HANDED_OFF") implies Set("MERGED", "HANDED_OFF").contains(next(phase)),
    (phase == "MERGED") implies FinalOutcomes.union(Set("MERGED")).contains(next(phase)),
    Set("HELD", "REVIEW").contains(phase) implies (next(Row) == Row),
    FinalOutcomes.contains(phase) implies and {
      next(attempt) == attempt, next(proof) == proof, next(merge) == merge,
      next(handoffs) == handoffs, next(observed) == observed,
      FinalOutcomes.contains(next(phase)),
      (phase != "INCONCLUSIVE") implies (next(phase) == phase or next(phase) == "REVIEW"),
    },
  }, Vars))

  val NoRepair = not(phase == "OBSERVED" and attempt == 2 and handoffs == 1)
  val NoThird = not(and {
    phase == "HELD", attempt == 3, proof.result == "FAIL", proof.version == attempt, proof.complete,
  })
  val NoReplay = not(phase == "MERGED" and input.client == 2 and input.reply == "EXISTING")
  val NoConflict = not(phase == "HANDED_OFF" and input.client == 2 and input.reply == "KEY_CONFLICT")
  val NoGap = not(and {
    phase == "HELD", proof.result == "PASS", proof.version == attempt, not(proof.complete),
  })
  val NoUnmet = phase != "UNMET"
  val NoUncertain = phase != "INCONCLUSIVE"
}

module MCDispatch {
  import DispatchSpec.*
  export DispatchSpec.*

  action init = DispatchInit
  action step = DispatchNext
}
