module MCApplication {
  import ReleaseSpec.* from "./MCRelease"
  import Application.* from "./Application"
  export ReleaseSpec.*
  export Application.*

  val BoundApproval = (phase != "EMPTY") implies and {
    digest == 1, mandate.order == digest, mandate.base == 10, mandate.current,
    mandate.signer == "maintainer", mandate.policy.orderDigest == digest,
    mandate.policy.inputs == 5, mandate.policy.epoch == 7, mandate.policy.generation == 3,
  }

  val InUse = phase == "CHECKING" or Delivered
  val CurrentAnswer = (InUse and answer.content != 0) implies and {
    launches.length() == attempt, buffer == attempt, answer.trial == attempt,
    answer.authenticated, answer.resolved, answer.criteria, answer.files,
  }
  val FrozenCandidate = (InUse and candidate.head != 0) implies and {
    answer.content != 0, candidate.parent == 10, candidate.scope,
    candidate.tree == answer.content, candidate.head == 10 * attempt + candidate.tree,
  }
  val VerifiedHandoff = Delivered implies and {
    candidate.head != 0, evidence.binding.order == digest, evidence.binding.policy == mandate.policy,
    evidence.binding.trial == attempt, evidence.binding.head == candidate.head,
    evidence.binding.tree == candidate.tree, evidence.issuer == "verifier",
    evidence.cases, evidence.positive, evidence.detected,
    evidence.receipt == 100 + candidate.head, evidence.vault == evidence.receipt,
  }

  temporal PinnedTrial = always(orKeep(and {
    (phase != "EMPTY") implies next(mandate) == mandate,
    (next(launches) != launches) implies and {
      phase == "CHECKING", launches.length() + 1 == attempt,
      next(buffer) == attempt, next(launches) == launches.append(attempt),
    },
    (next(attempt) == attempt) implies and {
      (answer.content != 0) implies next(answer) == answer,
      (candidate.head != 0) implies next(candidate) == candidate,
    },
    (handoffs > 0) implies next(evidence) == evidence,
  }, State))

  temporal Repairable = always(orKeep(and {
    (next(phase) == "CHECKING") implies next(failedTrees) == failedTrees,
    (phase == "CHECKING" and next(phase) == "READY") implies and {
      candidate.head != 0, not(failedTrees.contains(candidate.tree)),
      next(failedTrees) == failedTrees.union(Set(candidate.tree)),
    },
  }, State))

  temporal FreshWrite = always(orKeep(
    (next(issued) != issued or next(sent) != sent or (stage == "IDLE" and next(stage) == "PREPARED"))
    implies and {
      handoffs == 1, next(snapshot.policy) == evidence.binding.policy,
      next(snapshot.operation) == confirmed.length(), next(snapshot.atStage) == stage,
      next(snapshot.inputs) == 5, next(snapshot.epoch) == 7,
      next(snapshot.generation) == 3, next(snapshot.healthy), next(snapshot.authorized),
      next(snapshot.target) == 1,
      next(snapshot.actor) == ["publisher", "publisher", "verifier", "merger"].nth(confirmed.length()),
      next(snapshot.budget), next(snapshot.protected), next(snapshot.base) == 10,
      next(snapshot.head) == evidence.binding.head, next(snapshot.tree) == evidence.binding.tree,
      next(snapshot.receipt) == evidence.receipt,
      confirmed.length() > 1 implies next(snapshot.pr) == 17,
      confirmed.length() > 2 implies (next(snapshot.app) == 42 and next(snapshot.success) and next(snapshot.eligible)),
    }, State))

  val NoRepairSuccess = not(phase == "OBSERVED" and attempt == 2 and confirmed.length() == 4)
  val NoWrongSigner = not(input.reply == "REFUSED" and mandate.signer == "codex")
  val NoUnresolved = not(phase == "HELD" and not(answer.resolved) and candidate.head == 0)
  val NoStaleProof = not(phase == "HELD" and attempt == 2 and evidence.binding.trial == 1)
  val NoWrongTree = not(phase == "HELD" and evidence.binding.tree == 99)
  val NoRepeated = not(phase == "HELD" and proof.result == "REPEATED" and attempt == 2)
  val NoEpochChange = not(stage == "PREPARED" and snapshot.epoch == 8 and snapshot.inputs == 5 and not(live))
  val NoUnsentClaim = not(stage == "UNKNOWN" and issued.length() == 1 and sent == [] and not(live))
  temporal NoLateRecord = always(orKeep(not(and {
    phase == "HANDED_OFF", stage == "UNKNOWN", not(live), next(phase) == "MERGED",
  }), State))
}
