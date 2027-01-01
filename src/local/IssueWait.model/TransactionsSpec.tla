-------------------------- MODULE TransactionsSpec --------------------------
EXTENDS Naturals
VARIABLE t

\* R68. A later stop does not invalidate a previously issued right.
NoLateGrant ==
    t.scenario = "issuer" =>
        /\ t.sends <= 1 /\ (t.sends > 0 => t.issued)
        /\ t.issued =>
            /\ t.validAtClaim
            /\ IF t.notice THEN t.atClaim \in {{"ISSUE_BLOCKED"},{"ISSUE_ESCALATED"}}
               ELSE t.atClaim = {}

\* R69. A summary is consistent with a single committed selection.
Snapshot ==
    (t.scenario = "reader" /\ t.pc = "returned") =>
        t.scan = t.listed /\ t.count = t.listed /\ t.reserved = 15 * t.listed

\* R70. Reopening a slot preserves the error, budget distinction and retry deadline.
OriginalCause ==
    (t.scenario = "restart" /\ t.pc = "returned") =>
        /\ t.scans = 1 /\ t.report = t.original
        /\ t.wake = IF t.original.error = "GITHUB_WRITE_TOKEN_REQUIRED" THEN 60 ELSE 2

\* R71. Only unassigned open issues may show a dependency wait.
Priority ==
    (t.scenario = "display" /\ t.pc = "returned") =>
        LET i == t.issue
            dependency == ~i.closed /\ ~i.assigned /\ (i.declared \/ i.blockedBy > 0)
        IN /\ (t.state = "WAITING_FOR_DEPENDENCIES") = dependency
           /\ (t.state = "WAITING_FOR_SOURCE") = i.source
           /\ (t.state = "WAITING_FOR_UPDATE") = (~dependency /\ ~i.source)
=============================================================================
