----------------------------- MODULE IssueWait -----------------------------
EXTENDS Naturals, FiniteSets
\* synth: One instance, fixed source, N distinct configured issues. One time unit is the initial retry delay.
\* synth: Due timers are relative. Inter-slot elapsed time is a sequence of ticks. A scan uses its start time.
\* synth: Content, open/assigned flags and dependency counts reduce to a decision class plus a change bit.
\* synth: Monitor, ranking and available budget are abstract inputs. Zero means no candidate passes these gates.
\* synth: Only the committed scheduling state is durable. Remote publication and status readers are checked separately.
CONSTANTS N, Cap
VARIABLES facts, pending, changes, active, completed, reserved, stopped, merged, rejected
vars == <<facts, pending, changes, active, completed, reserved, stopped, merged, rejected>>
Ids == 1..N
WaitReasons == {"edit", "dependency", "source"}
Outcomes == WaitReasons \cup {"ready"}
Row(k, n) == [kind |-> k, delay |-> n, left |-> n]
Blank == [i \in Ids |-> Row("unread", 0)]

\* synth: An initialized instance has no scan, order or revocation.
Init ==
    /\ facts = Blank /\ pending = Blank /\ changes = {}
    /\ active = {} /\ completed = {} /\ reserved = 0
    /\ stopped = FALSE /\ merged = FALSE /\ rejected = FALSE

\* synth: store.rs issue_states projects a committed snapshot. Completion has priority over suspension.
State(i) ==
    IF i \in completed THEN "COMPLETED"          \* src: Some(false) => ("COMPLETED", None),
    ELSE IF stopped THEN "SUSPENDED"              \* src: _ if stopped => ("SUSPENDED", None),
    ELSE IF i \in active THEN "IN_PROGRESS"        \* src: Some(true) => ("IN_PROGRESS", None),
    ELSE CASE facts[i].kind = "unread" -> "UNREAD"   \* src: None if issue.is_null() => ("UNREAD", None),
           [] facts[i].kind = "source" -> "WAITING_FOR_SOURCE"
           [] facts[i].kind = "dependency" -> "WAITING_FOR_DEPENDENCIES"
           [] facts[i].kind = "edit" -> "WAITING_FOR_UPDATE"
           [] OTHER -> "READY"                \* src: None => ("READY", None),

\* synth: WaitingIssue::restore uses a previous exclusion only until the due time.
Due == {i \in Ids \ completed : facts[i].left = 0}  \* src: if at >= wait.next_check_at {
ReadIds == {i \in Ids : pending[i].kind # "unread"}
\* synth: A first observation or different exclusion class starts a fresh delay at fixed source.
Delay(i, k, changed) ==
    IF k = "ready" THEN 0
    ELSE IF changed \/ k # facts[i].kind THEN 1
    \* src: .map(|old| old.saturating_mul(2).min(settings.issue_retry_max_seconds))
    ELSE IF 2 * facts[i].delay > Cap THEN Cap ELSE 2 * facts[i].delay

\* synth: Each successful fetch is separate. A failed collection discards the whole pending selection.
Fetch(i, k, changed) ==
    /\ ~stopped /\ active = {} /\ i \in Due \ ReadIds
    /\ changes' = IF changed \/ k # facts[i].kind THEN changes \cup {i} ELSE changes
    /\ pending' = [pending EXCEPT ![i] = Row(k, Delay(i, k, changed))]
    /\ UNCHANGED <<facts, active, completed, reserved, stopped, merged, rejected>>

\* synth: Pre-commit failure has the same projection as a restart before record_scan commits.
Discard ==
    /\ pending # Blank /\ pending' = Blank /\ changes' = {}
    /\ UNCHANGED <<facts, active, completed, reserved, stopped, merged, rejected>>

\* synth: Store::record_scan commits the proof, selected work and reservation in one transaction.
Commit(pick) ==
    /\ active = {} /\ ReadIds = Due /\ ReadIds # {}
    /\ IF pick = 0 THEN TRUE
       ELSE ~stopped /\ pick \in ReadIds /\ pending[pick].kind = "ready"
    /\ facts' = [i \in Ids |-> IF i \in ReadIds THEN pending[i] ELSE facts[i]]
    /\ pending' = Blank /\ changes' = {}
    /\ active' = IF pick = 0 THEN {} ELSE {pick}
    /\ reserved' = reserved + IF pick = 0 THEN 0 ELSE 15  \* synth: One nonrefundable BUDGET per order.
    /\ UNCHANGED <<completed, stopped, merged, rejected>>

\* synth: Elapsed time only changes the distance to a deadline. Cached issue evidence does not age into permission.
Tick ==
    /\ ~stopped /\ pending = Blank /\ active = {}
    /\ \E i \in Ids : facts[i].left > 0
    /\ facts' = [i \in Ids |-> [facts[i] EXCEPT !.left = IF @ > 0 THEN @ - 1 ELSE 0]]
    /\ UNCHANGED <<pending, changes, active, completed, reserved, stopped, merged, rejected>>

\* synth: The stop transaction may commit during a scan or after an operation was sent.
Stop ==
    /\ ~stopped /\ stopped' = TRUE
    /\ UNCHANGED <<facts, pending, changes, active, completed, reserved, merged, rejected>>

\* synth: Store::recheck_issue commits an adverse observation and stop reason together.
Reject ==
    /\ active # {} /\ ~stopped /\ ~merged
    /\ rejected' = TRUE /\ stopped' = TRUE
    /\ UNCHANGED <<facts, pending, changes, active, completed, reserved, merged>>

\* synth: Successful operation with fresh authorization. An already sent merge may settle after stop.
SendMerge ==
    /\ active # {} /\ ~stopped /\ ~merged /\ merged' = TRUE
    /\ UNCHANGED <<facts, pending, changes, active, completed, reserved, stopped, rejected>>

\* synth: orders.active changes only on settlement. Final job evidence is outside this projection.
Settle ==
    /\ merged /\ completed' = completed \cup active /\ active' = {} /\ merged' = FALSE
    /\ UNCHANGED <<facts, pending, changes, reserved, stopped, rejected>>

\* synth: Terminal stopped snapshots stutter. No assumptions on GitHub availability or scheduling fairness.
Next ==
    \/ \E i \in Ids, k \in Outcomes, c \in BOOLEAN : Fetch(i, k, c)
    \/ \E p \in 0..N : Commit(p)
    \/ Discard \/ Tick \/ Stop \/ Reject \/ SendMerge \/ Settle
    \/ stopped /\ ~merged /\ pending = Blank /\ UNCHANGED vars
=============================================================================
