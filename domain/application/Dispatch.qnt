module Dispatch {
  const Clients: Set[int]
  pure val Digests = Set(1, 2)
  pure val Reports = Set("PASS", "FAIL", "UNKNOWN", "SURVIVED", "REPEATED")
  pure val Outcomes = Set("OBSERVED", "UNMET", "INCONCLUSIVE", "REVIEW")
  pure val NoCall = { client: 0, requested: 0, approved: false, reply: "NONE" }
  pure val NoProof = { version: 0, result: "NONE", complete: false }
  pure val NoMerge = { version: 0, verified: false }

  var phase: str
  var digest: int
  var attempt: int
  var proof: { version: int, result: str, complete: bool }
  var handoffs: int
  var merge: { version: int, verified: bool }
  var observed: int
  var input: { client: int, requested: int, approved: bool, reply: str }
  val Row = (phase, digest, attempt, proof, handoffs, merge, observed)
  val Vars = (Row, input)
  val Visible = (phase, attempt, handoffs)

  action DispatchInit = all {
    phase' = "EMPTY", digest' = 0, attempt' = 0, proof' = NoProof,
    handoffs' = 0, merge' = NoMerge, observed' = 0, input' = NoCall,
  }

  action Submit(c: int, d: int, approved: bool): bool = {
    val insert = phase == "EMPTY" and approved
    val reply = if (phase == "EMPTY") (if (approved) "NEW" else "REFUSED")
                else if (d == digest) "EXISTING" else "KEY_CONFLICT"
    all {
      input' = { client: c, requested: d, approved: approved, reply: reply },
      phase' = if (insert) "READY" else phase,
      digest' = if (insert) d else digest,
      attempt' = attempt, proof' = proof, handoffs' = handoffs, merge' = merge, observed' = observed,
    }
  }

  action Start = all {
    phase == "READY", attempt < 3,
    phase' = "CHECKING", attempt' = attempt + 1, proof' = NoProof, input' = NoCall,
    digest' = digest, handoffs' = handoffs, merge' = merge, observed' = observed,
  }

  action Hold = all {
    phase' = "HELD", input' = NoCall, digest' = digest, attempt' = attempt,
    proof' = proof, handoffs' = handoffs, merge' = merge, observed' = observed,
  }
  action RejectBase = all { phase == "READY", Hold }
  action Expire = all { Set("READY", "CHECKING").contains(phase), Hold }

  action Decide(a: int, result: str, complete: bool): bool = {
    val decision = if (a != attempt or not(complete)) "HELD"
                   else if (result == "PASS") "HANDED_OFF"
                   else if (result == "FAIL" and attempt < 3) "READY"
                   else "HELD"
    all {
      phase == "CHECKING",
      proof' = { version: a, result: result, complete: complete },
      phase' = decision,
      handoffs' = if (decision == "HANDED_OFF") handoffs + 1 else handoffs,
      input' = NoCall, digest' = digest, attempt' = attempt, merge' = merge, observed' = observed,
    }
  }

  action Confirm(a: int, verified: bool): bool = {
    val accept = a == attempt and verified
    all {
      phase == "HANDED_OFF",
      phase' = if (accept) "MERGED" else phase,
      merge' = if (accept) { version: a, verified: verified } else merge,
      input' = NoCall, digest' = digest, attempt' = attempt, proof' = proof,
      handoffs' = handoffs, observed' = observed,
    }
  }

  action Observe(a: int, outcome: str): bool = all {
    Outcomes.contains(outcome),
    or {
      phase == "MERGED",
      a == attempt and phase == "INCONCLUSIVE" and outcome != phase,
      a == attempt and Set("OBSERVED", "UNMET").contains(phase) and outcome == "REVIEW",
    },
    phase' = if (a == attempt) outcome else phase,
    observed' = if (a == attempt) a else observed,
    input' = NoCall, digest' = digest, attempt' = attempt,
    proof' = proof, handoffs' = handoffs, merge' = merge,
  }

  action Read = all {
    phase' = phase, digest' = digest, attempt' = attempt, proof' = proof,
    handoffs' = handoffs, merge' = merge, observed' = observed, input' = input,
  }

  action SubmitAny = {
    nondet c = Clients.oneOf()
    nondet d = Digests.oneOf()
    nondet ok = Set(true, false).oneOf()
    Submit(c, d, ok)
  }

  action DispatchNext = any {
    SubmitAny, Start, RejectBase, Expire,
    {
      nondet a = 1.to(3).oneOf()
      nondet r = Reports.oneOf()
      nondet full = Set(true, false).oneOf()
      Decide(a, r, full)
    },
    {
      nondet a = 1.to(3).oneOf()
      nondet ok = Set(true, false).oneOf()
      Confirm(a, ok)
    },
    {
      nondet a = 1.to(3).oneOf()
      nondet o = Outcomes.oneOf()
      Observe(a, o)
    },
    Read,
  }
}
