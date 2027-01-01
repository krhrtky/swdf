module Application {
  import Dispatch.* from "./Dispatch"
  import Release.* from "./Release"
  export Dispatch.*
  export Release.*

  // D, B and the protected plan are fixed for one K. Records stand for digest equality.
  pure val D = 1
  pure val B = 10
  type Policy = { orderDigest: int, inputs: int, epoch: int, generation: int }
  pure val P = { orderDigest: D, inputs: 5, epoch: 7, generation: 3 }
  type Mandate = { order: int, base: int, policy: Policy, signer: str, current: bool }
  pure val Original = { order: D, base: B, policy: P, signer: "maintainer", current: true }
  pure val Requests = Set(
    Original, Original.with("order", 2), Original.with("base", 11),
    Original.with("policy", P.with("orderDigest", 2)), Original.with("policy", P.with("inputs", 6)),
    Original.with("policy", P.with("epoch", 8)), Original.with("signer", "codex"),
    Original.with("current", false)
  )

  type Answer = { trial: int, authenticated: bool, resolved: bool, criteria: bool, files: bool, content: int }
  type Candidate = { parent: int, head: int, tree: int, scope: bool }
  type Binding = { order: int, policy: Policy, trial: int, head: int, tree: int }
  type Evidence = {
    binding: Binding, issuer: str, cases: bool, positive: bool, detected: bool, receipt: int, vault: int
  }
  type Snapshot = {
    operation: int, atStage: str,
    policy: Policy, inputs: int, epoch: int, generation: int, healthy: bool, authorized: bool,
    actor: str, budget: bool, target: int, base: int, head: int, tree: int, receipt: int,
    pr: int, app: int, success: bool, protected: bool, eligible: bool
  }

  var mandate: Mandate
  var launches: List[int]
  var buffer: int
  var answer: Answer
  var candidate: Candidate
  var evidence: Evidence
  var failedTrees: Set[int]
  var snapshot: Snapshot
  val Work = (mandate, launches, buffer, answer, candidate, evidence, failedTrees)
  val State = (AllVars, Work, snapshot)

  pure def codexAnswer(a: int, t: int): Answer =
    { trial: a, authenticated: true, resolved: true, criteria: true, files: true, content: t }
  pure val EmptyCandidate = { parent: 0, head: 0, tree: 0, scope: false }
  pure val NoBinding = { order: 0, policy: P, trial: 0, head: 0, tree: 0 }
  pure val EmptyEvidence = {
    binding: NoBinding, issuer: "none", cases: false, positive: false, detected: false, receipt: 0, vault: 0
  }
  pure val NoSnapshot = {
    operation: -1, atStage: "none",
    policy: P, inputs: 0, epoch: 0, generation: 0, healthy: false, authorized: false,
    actor: "none", budget: false, target: 0, base: 0, head: 0, tree: 0, receipt: 0,
    pr: 0, app: 0, success: false, protected: false, eligible: false
  }

  action init = all {
    ReleaseInit, mandate' = Original.with("current", false), launches' = [], buffer' = 0,
    answer' = codexAnswer(0, 0), candidate' = EmptyCandidate, evidence' = EmptyEvidence,
    failedTrees' = Set(), snapshot' = NoSnapshot,
  }

  action keepTrial = all {
    launches' = launches, buffer' = buffer, answer' = answer, candidate' = candidate,
    evidence' = evidence, failedTrees' = failedTrees,
  }
  action keepWork = all { mandate' = mandate, keepTrial }
  action keepOutside = all { keepNetwork, mandate' = mandate, snapshot' = snapshot }

  action Admit(m: Mandate): bool = all {
    phase == "EMPTY",
    Submit(1, D, and {
      m.order == D, m.base == B, m.policy == P, m.signer == "maintainer", m.current,
    }),
    mandate' = m, keepTrial, keepNetwork, snapshot' = snapshot,
  }

  action Reserve = all {
    Start, keepOutside, launches' = launches, buffer' = 0, answer' = codexAnswer(0, 0),
    candidate' = EmptyCandidate, evidence' = EmptyEvidence, failedTrees' = failedTrees,
  }

  // The reserved stdin digest has one symbol per trial. Zero denotes an altered buffer.
  action Launch(actual: int): bool = all {
    phase == "CHECKING", launches.length() < attempt,
    if (actual == attempt) all { Read, launches' = launches.append(attempt) }
    else all { Expire, launches' = launches },
    buffer' = actual, answer' = answer, candidate' = candidate, evidence' = evidence,
    failedTrees' = failedTrees, keepOutside,
  }

  val Replies = {
    val a = codexAnswer(attempt, 1)
    Set(a, codexAnswer(attempt, 2), a.with("trial", attempt - 1), a.with("authenticated", false),
        a.with("resolved", false), a.with("criteria", false), a.with("files", false))
  }
  action Receive(r: Answer): bool = all {
    phase == "CHECKING", launches.length() == attempt, answer.content == 0,
    if (r.trial == attempt and r.authenticated and r.resolved and r.criteria and r.files)
      Read else Decide(attempt, "UNKNOWN", false),
    answer' = r, launches' = launches, buffer' = buffer, candidate' = candidate,
    evidence' = evidence, failedTrees' = failedTrees, keepOutside,
  }

  val Frozen = { parent: B, head: 10 * attempt + answer.content, tree: answer.content, scope: true }
  action Freeze(c: Candidate): bool = all {
    phase == "CHECKING", answer.content != 0, candidate.head == 0,
    if (c.parent == mandate.base and c.scope and c.tree == answer.content)
      all { Read, candidate' = c }
    else all { Decide(attempt, "UNKNOWN", false), candidate' = EmptyCandidate },
    answer' = answer, launches' = launches, buffer' = buffer,
    evidence' = evidence, failedTrees' = failedTrees, keepOutside,
  }

  val E = { order: digest, policy: mandate.policy, trial: attempt, head: candidate.head, tree: candidate.tree }
  // One complete set of passing artifacts per E. The other receipt symbol is unrelated.
  val ReportsForCandidate = {
    val good = { binding: E, issuer: "verifier", cases: true, positive: true, detected: true,
                 receipt: 100 + candidate.head, vault: 100 + candidate.head }
    Set(good, good.with("issuer", "codex"), good.with("cases", false),
        good.with("positive", false), good.with("detected", false),
        good.with("receipt", 0), good.with("vault", 0), good.with("receipt", 0).with("vault", 0),
        good.with("binding", E.with("order", 2)),
        good.with("binding", E.with("policy", P.with("inputs", 6))),
        good.with("binding", E.with("trial", attempt - 1)),
        good.with("binding", E.with("head", 99)), good.with("binding", E.with("tree", 99)))
  }

  action Verify(e: Evidence): bool = all {
    phase == "CHECKING", candidate.head != 0,
    Decide(attempt, if (e.detected) "PASS" else "SURVIVED", and {
      e.binding == E, e.issuer == "verifier", e.cases, e.positive,
      e.receipt == 100 + candidate.head, e.vault == e.receipt,
    }),
    evidence' = e, candidate' = candidate, answer' = answer, launches' = launches,
    buffer' = buffer, failedTrees' = Set(), keepOutside,
  }

  // A single reproducible failure set lets two trials fail on the same or different trees.
  action Violation = all {
    phase == "CHECKING", candidate.head != 0,
    Decide(attempt, if (failedTrees.contains(candidate.tree)) "REPEATED" else "FAIL", true),
    failedTrees' = failedTrees.union(Set(candidate.tree)),
    evidence' = evidence, candidate' = candidate, answer' = answer, launches' = launches,
    buffer' = buffer, keepOutside,
  }

  val Actor = if (confirmed.length() < 2) "publisher"
              else if (confirmed.length() == 2) "verifier" else "merger"
  val Views = {
    val v = { operation: confirmed.length(), atStage: stage, policy: P, inputs: 5, epoch: 7,
              generation: 3, healthy: true, authorized: true,
              actor: Actor, budget: true, target: 1, base: B, head: candidate.head,
              tree: candidate.tree, receipt: evidence.receipt,
              pr: if (confirmed.length() >= 2) 17 else 0, app: if (confirmed.length() == 3) 42 else 0,
              success: confirmed.length() == 3, protected: true, eligible: confirmed.length() == 3 }
    val common = Set(v, v.with("inputs", 6), v.with("epoch", 8), v.with("generation", 4),
      v.with("operation", confirmed.length() - 1), v.with("atStage", "previous"),
      v.with("policy", P.with("inputs", 6)), v.with("target", 2), v.with("actor", "codex"),
      v.with("healthy", false), v.with("authorized", false), v.with("budget", false),
      v.with("base", 11), v.with("head", 99), v.with("tree", 99), v.with("receipt", 0),
      v.with("protected", false))
    common.union(if (confirmed.length() >= 2) Set(v.with("pr", 18)) else Set())
          .union(if (confirmed.length() == 3)
            Set(v.with("app", 43), v.with("success", false), v.with("eligible", false)) else Set())
  }

  action Recheck(v: Snapshot): bool = {
    val ok = and {
      v.operation == confirmed.length(), v.atStage == stage,
      v.policy == mandate.policy, v.inputs == mandate.policy.inputs, v.epoch == mandate.policy.epoch,
      v.generation == mandate.policy.generation, v.healthy, v.authorized, v.budget,
      v.target == 1, v.actor == Actor,
      v.base == mandate.base, v.head == candidate.head, v.tree == candidate.tree,
      v.receipt == evidence.vault, v.protected,
      confirmed.length() >= 2 implies v.pr == 17,
      confirmed.length() == 3 implies (v.app == 42 and v.success and v.eligible),
    }
    all {
      phase == "HANDED_OFF", live, Set("IDLE", "PREPARED", "CLAIMED").contains(stage),
      if (ok) any { Prepare, Claim, Transmit } else Revoke,
      keepWork, snapshot' = v,
    }
  }

  // Release.Local would allow Submit, Start and Decide without the checks above.
  action step = any {
    { nondet m = Requests.oneOf()
      Admit(m) },
    { nondet d = Digests.oneOf()
      all { phase != "EMPTY", Submit(1, d, false), keepNetwork, keepWork, snapshot' = snapshot } },
    all { Read, keepNetwork, keepWork, snapshot' = snapshot },
    all { any { RejectBase, Expire }, keepOutside, keepTrial },
    Reserve,
    { nondet actual = Set(0, attempt).oneOf()
      Launch(actual) },
    { nondet r = Replies.oneOf()
      Receive(r) },
    { nondet c = Set(Frozen, Frozen.with("parent", 11), Frozen.with("scope", false),
                     Frozen.with("tree", 99)).oneOf()
      Freeze(c) },
    { nondet e = ReportsForCandidate.oneOf()
      Verify(e) },
    Violation,
    { nondet v = Views.oneOf()
      Recheck(v) },
    all { any { Revoke, Uncertain, Resolve, Record, Stop, DetectConflict, Fenced }, keepWork, snapshot' = snapshot },
    { nondet outcome = Outcomes.oneOf()
      all { Observe(attempt, outcome), keepNetwork, keepWork, snapshot' = snapshot } },
  }
}
