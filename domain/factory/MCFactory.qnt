module MCFactory {
  import Factory.* from "./Factory"
  export Factory.*

  val TypeOK = and {
    Set("VERIFY", "PUBLISHED", "ISSUED", "UNKNOWN", "HELD", "MERGED").contains(phase),
    1.to(Limit).contains(attempt), readers.subseteq(Workers),
    fresh.subseteq(Set("base", "head", "policy", "profile", "evidence")),
    0.to(attempt).contains(proof.attemptId),
    proof.results.keys() == Mutants,
    Mutants.forall(m => Set("detected", "survived", "wrongReason", "unknown", "missing")
      .contains(proof.results.get(m))),
    Set([], ["base"], ["other"], ["base", "other"]).contains(proof.parents),
    passed.keys() == Checks, Checks.forall(c => 0.to(attempt).contains(passed.get(c))),
    sends >= 0,
    Set("none", "flight", "applied", "lost", "denied").contains(remote),
  }

  val Complete = (phase == "PUBLISHED" or sends > 0) implies
    (Checks != Set() and Checks.forall(c => passed.get(c) == attempt))
  val Once = sends <= 1
  temporal Authorized = always(orKeep(and {
    (next(attempt) > attempt) implies (fresh == Inputs),
    (next(sends) > sends) implies and {
      phase == "PUBLISHED", readers != Set(), fresh.contains("policy"),
    },
  }, vars))
  val ExactRefs = (remote == "applied") implies
    (Set("base", "head").subseteq(fresh) and sends == 1)
  val Truthful = (phase == "MERGED") implies (remote == "applied")
  temporal Stable = always(orKeep(and {
    (phase == "UNKNOWN") implies (next(sends) == sends),
    Set("MERGED", "HELD").contains(phase) implies (next(phase) == phase),
  }, vars))
  val Capability = (phase == "PUBLISHED" or sends > 0) implies and {
    proof.attemptId == attempt, proof.normal,
    Mutants != Set(), Mutants.filter(m => proof.results.get(m) == "detected") == Mutants,
  }
  temporal Validity = always(orKeep(
    ((phase != "PUBLISHED" and next(phase) == "PUBLISHED") or next(sends) > sends) implies and {
      next(proof.parents) == ["base"],
      fresh.contains("profile"), fresh.contains("evidence"),
      (next(sends) > sends) implies (next(proof) == proof),
    }, vars))

  val NoOldPass = (attempt == 2 and passed.get("publicTest") == 1) implies (phase != "PUBLISHED")
  val LostIsUnknown = (remote == "lost" and phase != "ISSUED") implies (phase == "UNKNOWN")
  val NoSendAfterStop = (phase == "PUBLISHED" and not(fresh.contains("policy"))) implies
    not(enabled(Issue("a")))
  val WrongParentBlocked = (proof.parents == ["other"]) implies (phase == "HELD")
  val NoStaleEvidence = (phase == "PUBLISHED" and not(fresh.contains("evidence"))) implies
    not(enabled(Issue("a")))

  val Simulation = and {
    TypeOK, Complete, Once, ExactRefs, Truthful, Capability,
    NoOldPass, LostIsUnknown, WrongParentBlocked,
  }

  val Witness01 = and { attempt == 2, phase == "MERGED", readers != Set() }
  val Witness02 = phase == "UNKNOWN" and remote == "applied"
  val Witness03 = phase == "UNKNOWN" and remote == "lost"
  val Witness04 = and { phase == "PUBLISHED", readers.contains("a"), not(fresh.contains("policy")) }
  val Witness05 = not(fresh.contains("base")) and enabled(Issue("a"))
  val Witness06 = and { attempt == 2, passed.get("publicTest") == 1, phase == "VERIFY" }
  val Witness07 = phase == "HELD" and remote == "denied"
  val Witness08 = and {
    phase == "HELD", proof.parents == ["other"], proof.normal, proof.attemptId == attempt,
    Mutants.forall(m => proof.results.get(m) == "detected"),
  }
  val Witness09 = and {
    phase == "HELD", proof.attemptId == 1, attempt == 2, proof.normal, proof.parents == ["base"],
    Mutants.forall(m => proof.results.get(m) == "detected"),
  }
  val Witness10 = and { phase == "PUBLISHED", readers.contains("a"), not(fresh.contains("profile")) }
  val Witness11 = and { phase == "PUBLISHED", readers.contains("a"), not(fresh.contains("evidence")) }
  val Witness12 = phase == "MERGED" and not(fresh.contains("evidence"))
}

module NormalFactory {
  import MCFactory(environment = "normal").*
  observation Published = phase == "PUBLISHED"
  observation Issued = phase == "ISSUED" and sends == 1 and remote == "flight"
  observation Merged = phase == "MERGED" and sends == 1 and remote == "applied"
}

module FaultFactory {
  import MCFactory(environment = "fault").*
  observation Revoked = phase == "PUBLISHED" and readers != Set() and not(fresh.contains("policy")) and sends == 0
  observation ReplyLost = phase == "UNKNOWN" and remote == "applied" and sends == 1
  observation Undelivered = phase == "UNKNOWN" and remote == "lost" and sends == 1
  observation Rejected = phase == "HELD" and remote == "denied" and sends == 1
}
