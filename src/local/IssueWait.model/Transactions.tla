---------------------------- MODULE Transactions ----------------------------
EXTENDS Naturals, FiniteSets
\* synth: Each scenario isolates one observable boundary of the Rust implementation.
\* synth: Legacy replays the previous transaction boundaries with the same input choices.
CONSTANT Legacy
VARIABLE t

\* synth: Store::summary reads the latest scan, then usage, then orders. A version is 0 or 1.
\* synth: One concurrent record_scan commits both the ready decision and the first order.
Reader == [scenario |-> "reader", pc |-> "start", db |-> 0, snapshot |-> 0,
           scan |-> 0, count |-> 0, reserved |-> 0, listed |-> 0]
ReadScan == t.pc = "start" /\ t' = [t EXCEPT !.pc = "scan", !.snapshot = t.db, !.scan = t.db]
Book == t.db = 0 /\ t' = [t EXCEPT !.db = 1]
Visible == IF Legacy THEN t.db ELSE t.snapshot
ReadUsage == t.pc = "scan" /\ t' = [t EXCEPT !.pc = "usage", !.count = Visible, !.reserved = 15 * Visible]
ReadOrders == t.pc = "usage" /\ t' = [t EXCEPT !.pc = "returned", !.listed = Visible]

\* synth: One key. BEGIN IMMEDIATE serializes claim and revocation. The remote send follows commit.
\* synth: A normal claim needs no stops. The suspension notice needs exactly its own issue stop.
Issuer(stop) == [scenario |-> "issuer", pc |-> "start", notice |-> stop # "none",
                 stops |-> IF stop = "none" THEN {} ELSE {stop}, valid |-> TRUE,
                 atClaim |-> {}, validAtClaim |-> TRUE, issued |-> FALSE, sends |-> 0]
Eligible == t.valid /\ IF t.notice THEN Cardinality(t.stops) = 1 ELSE t.stops = {}
Check == t.pc = "start" /\ Eligible /\ t' = [t EXCEPT !.pc = "checked"]
Revoke == "REVOKED" \notin t.stops /\ t' = [t EXCEPT !.stops = @ \cup {"REVOKED"}]
Expire == t.valid /\ t' = [t EXCEPT !.valid = FALSE]
Claim == t.pc = "checked" /\ ~t.issued /\ (Legacy \/ Eligible)
         /\ t' = [t EXCEPT !.pc = "claimed", !.issued = TRUE,
                   !.atClaim = t.stops, !.validAtClaim = t.valid]
Send == t.pc = "claimed" /\ t' = [t EXCEPT !.pc = "sent", !.sends = @ + 1]
LoseReply == t.pc \in {"claimed","sent"} /\ t' = [t EXCEPT !.pc = "start"]

\* synth: A slot without an order has one final decision to recover. Time is relative to selection.
\* synth: The normal interval is 1, restart at 1, wait due at 60, delegation valid beyond the wait.
Feedback == [reason |-> "GITHUB_PUBLICATION_HELD", error |-> "GITHUB_WRITE_TOKEN_REQUIRED"]
Limit == [reason |-> "LIMIT", error |-> "none"]
Empty == [reason |-> "none", error |-> "none"]
Restart(cause) == [scenario |-> "restart", pc |-> "start", original |-> cause,
                   saved |-> Empty, report |-> cause, wake |-> 0, scans |-> 0]
Record == t.pc = "start" /\ t' = [t EXCEPT !.pc = "recorded", !.scans = @ + 1,
                                            !.saved = IF Legacy THEN Empty ELSE t.report]
Crash == t.pc = "recorded" /\ t' = [t EXCEPT !.pc = "lost", !.report = Empty]
Recover == t.pc = "lost" /\ t' = [t EXCEPT !.pc = "recorded",
                                   !.report = IF t.saved = Empty THEN Limit ELSE t.saved]
Finish == t.pc = "recorded" /\ t' = [t EXCEPT !.pc = "returned",
                                     !.wake = IF t.report.reason = "GITHUB_PUBLICATION_HELD" THEN 60 ELSE 2]

\* synth: Projection of an unstarted waiting issue. Source checks run only for eligible issues.
\* synth: IssueWait covers the other branches (completed, stopped, active, unread, ready).
WaitInput == [closed : BOOLEAN, assigned : BOOLEAN, blockedBy : 0..1, declared : BOOLEAN, source : BOOLEAN]
Waiting(i) == [scenario |-> "display", pc |-> "start", issue |-> i, state |-> ""]
Display ==
    LET i == t.issue IN
    /\ t.pc = "start"
    /\ t' = [t EXCEPT !.pc = "returned", !.state =
        IF ~Legacy /\ (i.closed \/ i.assigned) THEN "WAITING_FOR_UPDATE"
        ELSE IF i.source THEN "WAITING_FOR_SOURCE"
        ELSE IF i.blockedBy > 0 \/ i.declared THEN "WAITING_FOR_DEPENDENCIES"
        ELSE "WAITING_FOR_UPDATE"]

Init ==
    \/ t = Reader
    \/ \E stop \in {"none","ISSUE_BLOCKED","ISSUE_ESCALATED"} : t = Issuer(stop)
    \/ \E cause \in {Feedback,Limit} : t = Restart(cause)
    \/ \E i \in WaitInput :
        /\ i.source => ~(i.closed \/ i.assigned \/ i.blockedBy > 0 \/ i.declared)
        /\ i.declared => ~(i.closed \/ i.assigned)
        /\ t = Waiting(i)

Next ==
    \/ t.scenario = "reader" /\ (ReadScan \/ Book \/ ReadUsage \/ ReadOrders)
    \/ t.scenario = "issuer" /\ (Check \/ Revoke \/ Expire \/ Claim \/ Send \/ LoseReply)
    \/ t.scenario = "restart" /\ (Record \/ Crash \/ Recover \/ Finish)
    \/ t.scenario = "display" /\ Display
    \/ UNCHANGED t
=============================================================================
