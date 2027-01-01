module Factory {
  const environment: str
  pure val unrestricted = environment == "all"
  // TLC overrides the simulation bounds for spot checks, expansion and trace replay.
  pure val Checks = Set("publicTest", "hiddenTest")
  pure val Workers = Set("a", "b")
  pure val Mutants = Set("wrongParent", "staleReceipt")
  pure val Limit = 3

  pure val Inputs = Set("base", "head", "policy", "profile", "evidence")
  pure val Outcomes = Set("detected", "survived", "wrongReason", "unknown", "missing")
  pure val Parents = Set(["base"], ["other"], ["base", "other"])

  type Proof = { attemptId: int, normal: bool, results: str -> str, parents: List[str] }
  var phase: str
  var attempt: int
  var passed: str -> int
  var fresh: Set[str]
  var readers: Set[str]
  var sends: int
  var remote: str
  var proof: Proof
  val vars = (phase, attempt, passed, fresh, readers, sends, remote, proof)

  action init = all {
    phase' = "VERIFY", attempt' = 1,
    passed' = Checks.mapBy(_ => 0), fresh' = Inputs,
    readers' = Set(), sends' = 0, remote' = "none",
    proof' = { attemptId: 0, normal: false, results: Mutants.mapBy(_ => "missing"), parents: [] },
  }

  action Report(c: str, a: int): bool = all {
    phase == "VERIFY", a == attempt, passed.get(c) != a,
    passed' = passed.set(c, a),
    phase' = phase, attempt' = attempt, fresh' = fresh, readers' = readers,
    sends' = sends, remote' = remote, proof' = proof,
  }

  // Keep old passes so that reusing one after repair remains observable.
  action Repair = all {
    phase == "VERIFY", attempt < Limit, fresh == Inputs,
    Checks.exists(c => passed.get(c) != attempt),
    attempt' = attempt + 1,
    phase' = phase, passed' = passed, fresh' = fresh, readers' = readers,
    sends' = sends, remote' = remote, proof' = proof,
  }

  action PublishFrom(
    attempts: Set[int], controls: Set[bool], reports: Set[str -> str], histories: Set[List[str]]
  ): bool = all {
    phase == "VERIFY", fresh == Inputs,
    Checks.forall(c => passed.get(c) == attempt),
    {
      nondet receipt = attempts.oneOf()
      nondet normal = controls.oneOf()
      nondet results = reports.oneOf()
      nondet parents = histories.oneOf()
      all {
        proof' = { attemptId: receipt, normal: normal, results: results, parents: parents },
        phase' = if (and {
          normal, receipt == attempt,
          Mutants.forall(m => results.get(m) == "detected"),
          parents == ["base"],
        }) "PUBLISHED" else "HELD",
      }
    },
    attempt' = attempt, passed' = passed, fresh' = fresh, readers' = readers,
    sends' = sends, remote' = remote,
  }

  action Publish =
    if (unrestricted)
      PublishFrom(1.to(attempt), Set(true, false), Mutants.setOfMaps(Outcomes), Parents)
    else
      PublishFrom(Set(attempt), Set(true), Set(Mutants.mapBy(_ => "detected")), Set(["base"]))

  action Read(w: str): bool = all {
    phase == "PUBLISHED", not(readers.contains(w)), fresh == Inputs,
    readers' = readers.union(Set(w)),
    phase' = phase, attempt' = attempt, passed' = passed, fresh' = fresh,
    sends' = sends, remote' = remote, proof' = proof,
  }

  // CAS sees known revocations but not a remote ref move after the last read.
  action Issue(w: str): bool = all {
    phase == "PUBLISHED", readers.contains(w), fresh.contains("policy"),
    Set("profile", "evidence").subseteq(fresh),
    phase' = "ISSUED", sends' = sends + 1, remote' = "flight",
    readers' = readers.exclude(Set(w)),
    attempt' = attempt, passed' = passed, fresh' = fresh, proof' = proof,
  }

  action Invalidate(i: str): bool = all {
    phase != "HELD", fresh.contains(i), Set("none", "flight").contains(remote),
    fresh' = fresh.exclude(Set(i)),
    phase' = phase, attempt' = attempt, passed' = passed, readers' = readers,
    sends' = sends, remote' = remote, proof' = proof,
  }

  action Deliver(outcome: str): bool = all {
    remote' = outcome,
    phase' = phase, attempt' = attempt, passed' = passed, fresh' = fresh,
    readers' = readers, sends' = sends, proof' = proof,
  }

  action Apply = all { remote == "flight", Set("base", "head").subseteq(fresh), Deliver("applied") }
  action Lose = all { remote == "flight", Deliver("lost") }
  action Deny = all { remote == "flight", Deliver("denied") }

  action Move(target: str): bool = all {
    phase' = target,
    attempt' = attempt, passed' = passed, fresh' = fresh, readers' = readers,
    sends' = sends, remote' = remote, proof' = proof,
  }

  action Timeout = all { phase == "ISSUED", Move("UNKNOWN") }
  action Observe = all {
    Set("ISSUED", "UNKNOWN").contains(phase), Set("applied", "denied").contains(remote),
    Move(if (remote == "applied") "MERGED" else "HELD"),
  }
  action Hold = all { Set("VERIFY", "PUBLISHED").contains(phase), Move("HELD") }

  action step = any {
    {
      nondet c = (if (unrestricted) Checks else Checks.filter(k => passed.get(k) != attempt)).oneOf()
      nondet a = (if (unrestricted) 1.to(Limit) else Set(attempt)).oneOf()
      Report(c, a)
    },
    all { unrestricted, Repair }, Publish,
    {
      nondet w = Workers.oneOf()
      any { Read(w), Issue(w) }
    },
    {
      nondet i = Inputs.oneOf()
      all {
        if (unrestricted) true else (environment == "fault" and readers != Set()),
        Invalidate(i),
      }
    },
    Apply, Observe,
    all { environment != "normal", any { Lose, Deny, Timeout } },
    all { unrestricted, Hold },
    all {
      Set("MERGED", "HELD").contains(phase) or (phase == "UNKNOWN" and remote == "lost"),
      Move(phase),
    },
  }
}
