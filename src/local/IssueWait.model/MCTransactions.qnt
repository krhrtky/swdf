module MCTransactions {
  import Transactions.* from "./Transactions"
  export Transactions.*

  val FreshInput = match t {
    | Monitor(r) => and {
      r.committedAt < 2,
      r.checked implies (enabled(CommitInput(r)) == (r.age < 2)),
    }
    | _ => true
  }

  // R68. Later revocations cannot invalidate a right already issued.
  val NoLateGrant = match t {
    | Issuer(p) => and {
      p.sends <= 1, (p.sends > 0) implies p.issued,
      p.issued implies and {
        p.validAtClaim,
        if (p.notice) Set(Set("ISSUE_BLOCKED"), Set("ISSUE_ESCALATED")).contains(p.atClaim)
        else p.atClaim == Set(),
      },
    }
    | _ => true
  }

  val Snapshot = match t {
    | Reader(r) => (r.pc == "returned") implies and {
      r.scan == r.listed, r.count == r.listed, r.reserved == 15 * r.listed,
    }
    | _ => true
  }

  val OriginalCause = match t {
    | Restart(s) => (s.pc == "returned") implies and {
      s.scans == 1, s.report == s.original,
      s.wake == (if (s.original.error == "GITHUB_WRITE_TOKEN_REQUIRED") 60 else 2),
    }
    | _ => true
  }

  val Priority = match t {
    | Waiting(d) => {
      val i = d.issue
      val dependency = not(i.closed) and not(i.assigned) and (i.declared or i.blockedBy > 0)
      (d.pc == "returned") implies and {
        (d.state == "WAITING_FOR_DEPENDENCIES") == dependency,
        (d.state == "WAITING_FOR_SOURCE") == i.source,
        (d.state == "WAITING_FOR_UPDATE") == (not(dependency) and not(i.source)),
      }
    }
    | _ => true
  }
}
