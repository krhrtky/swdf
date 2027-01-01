module Transactions {
  // Each scenario isolates one transaction boundary. Legacy uses the same inputs
  // with the previous ordering of writes, reads and checks.
  const Legacy: bool
  type Summary = {
    pc: str, db: int, snapshot: int, scan: int, count: int, reserved: int, listed: int,
  }
  type Publication = {
    pc: str, notice: bool, stops: Set[str], valid: bool, atClaim: Set[str],
    validAtClaim: bool, issued: bool, sends: int,
  }
  type Cause = { reason: str, error: str }
  type Slot = { pc: str, original: Cause, saved: Cause, report: Cause, wake: int, scans: int }
  type Issue = { closed: bool, assigned: bool, blockedBy: int, declared: bool, source: bool }
  type Status = { pc: str, issue: Issue, state: str }
  type Input = { pc: str, checked: bool, age: int, committedAt: int }
  type Scenario = Reader(Summary) | Issuer(Publication) | Restart(Slot) | Waiting(Status) | Monitor(Input)
  var t: Scenario

  // Approval is still valid. A lock wait can outlast the source snapshot alone.
  action CheckInput(r: Input): bool = all {
    r.pc != "done", not(r.checked), r.age < 2, t' = Monitor(r.with("checked", true)),
  }
  action AgeInput(r: Input): bool = all {
    r.age < 2, t' = Monitor(r.with("age", r.age + 1)),
  }
  action CommitInput(r: Input): bool = all {
    r.checked, Legacy or r.age < 2,
    t' = Monitor(r.with("checked", false).with("committedAt", r.age).with("pc",
      if (r.pc == "reserve") "claim" else if (r.pc == "claim") "send" else "done")),
  }

  // A concurrent Store::record_scan commits the decision and order together.
  // Store::summary must read one version across all three queries.
  pure def Visible(r: Summary): int = if (Legacy) r.db else r.snapshot
  action ReadScan(r: Summary): bool = all {
    r.pc == "start", t' = Reader(r.with("pc", "scan").with("snapshot", r.db).with("scan", r.db)),
  }
  action Book(r: Summary): bool = all { r.db == 0, t' = Reader(r.with("db", 1)) }
  action ReadUsage(r: Summary): bool = all {
    r.pc == "scan",
    t' = Reader(r.with("pc", "usage").with("count", Visible(r)).with("reserved", 15 * Visible(r))),
  }
  action ReadOrders(r: Summary): bool = all {
    r.pc == "usage", t' = Reader(r.with("pc", "returned").with("listed", Visible(r))),
  }

  // BEGIN IMMEDIATE serializes a single key's claim with revocation. A suspension
  // notice requires its own issue stop. Sending takes place after the commit.
  pure def Eligible(p: Publication): bool =
    p.valid and (if (p.notice) p.stops.size() == 1 else p.stops == Set())
  action Check(p: Publication): bool = all {
    p.pc == "start", Eligible(p), t' = Issuer(p.with("pc", "checked")),
  }
  action Revoke(p: Publication): bool = all {
    not(p.stops.contains("REVOKED")), t' = Issuer(p.with("stops", p.stops.union(Set("REVOKED")))),
  }
  action Expire(p: Publication): bool = all { p.valid, t' = Issuer(p.with("valid", false)) }
  action Claim(p: Publication): bool = all {
    p.pc == "checked", not(p.issued), Legacy or Eligible(p),
    t' = Issuer(p.with("pc", "claimed").with("issued", true)
      .with("atClaim", p.stops).with("validAtClaim", p.valid)),
  }
  action Send(p: Publication): bool = all {
    p.pc == "claimed", t' = Issuer(p.with("pc", "sent").with("sends", p.sends + 1)),
  }
  action LoseReply(p: Publication): bool = all {
    Set("claimed", "sent").contains(p.pc), t' = Issuer(p.with("pc", "start")),
  }

  // A slot without an order restarts at time 1, one interval after selection.
  // Delegation remains valid beyond the held publication's deadline at time 60.
  pure val Feedback = { reason: "GITHUB_PUBLICATION_HELD", error: "GITHUB_WRITE_TOKEN_REQUIRED" }
  pure val Limit = { reason: "LIMIT", error: "none" }
  pure val Empty = { reason: "none", error: "none" }
  action Record(s: Slot): bool = all {
    s.pc == "start",
    t' = Restart(s.with("pc", "recorded").with("scans", s.scans + 1)
      .with("saved", if (Legacy) Empty else s.report)),
  }
  action Crash(s: Slot): bool = all {
    s.pc == "recorded", t' = Restart(s.with("pc", "lost").with("report", Empty)),
  }
  action Recover(s: Slot): bool = all {
    s.pc == "lost",
    t' = Restart(s.with("pc", "recorded").with("report", if (s.saved == Empty) Limit else s.saved)),
  }
  action Finish(s: Slot): bool = all {
    s.pc == "recorded",
    t' = Restart(s.with("pc", "returned")
      .with("wake", if (s.report.reason == "GITHUB_PUBLICATION_HELD") 60 else 2)),
  }

  // IssueWait covers non-waiting states. A source check requires an eligible issue.
  pure def WaitState(i: Issue): str =
    if (not(Legacy) and (i.closed or i.assigned)) "WAITING_FOR_UPDATE"
    else if (i.source) "WAITING_FOR_SOURCE"
    else if (i.blockedBy > 0 or i.declared) "WAITING_FOR_DEPENDENCIES"
    else "WAITING_FOR_UPDATE"
  action Display(d: Status): bool = all {
    d.pc == "start", t' = Waiting(d.with("pc", "returned").with("state", WaitState(d.issue))),
  }

  action init = any {
    t' = Monitor({ pc: "reserve", checked: false, age: 0, committedAt: 0 }),
    t' = Reader({ pc: "start", db: 0, snapshot: 0, scan: 0, count: 0, reserved: 0, listed: 0 }),
    {
      nondet stop = Set("none", "ISSUE_BLOCKED", "ISSUE_ESCALATED").oneOf()
      t' = Issuer({
        pc: "start", notice: stop != "none", stops: if (stop == "none") Set() else Set(stop),
        valid: true, atClaim: Set(), validAtClaim: true, issued: false, sends: 0,
      })
    },
    {
      nondet cause = Set(Feedback, Limit).oneOf()
      t' = Restart({ pc: "start", original: cause, saved: Empty, report: cause, wake: 0, scans: 0 })
    },
    {
      nondet closed = Set(false, true).oneOf()
      nondet assigned = Set(false, true).oneOf()
      nondet blockedBy = 0.to(1).oneOf()
      nondet declared = Set(false, true).oneOf()
      nondet source = Set(false, true).oneOf()
      all {
        source implies not(closed or assigned or blockedBy > 0 or declared),
        declared implies not(closed or assigned),
        t' = Waiting({
          pc: "start", state: "",
          issue: { closed: closed, assigned: assigned, blockedBy: blockedBy, declared: declared, source: source },
        }),
      }
    },
  }

  action step = any {
    match t {
      | Monitor(r) => any { CheckInput(r), AgeInput(r), CommitInput(r) }
      | Reader(r) => any { ReadScan(r), Book(r), ReadUsage(r), ReadOrders(r) }
      | Issuer(p) => any { Check(p), Revoke(p), Expire(p), Claim(p), Send(p), LoseReply(p) }
      | Restart(s) => any { Record(s), Crash(s), Recover(s), Finish(s) }
      | Waiting(d) => Display(d)
    },
    t' = t,
  }
}
