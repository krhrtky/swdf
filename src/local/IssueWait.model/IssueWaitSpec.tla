--------------------------- MODULE IssueWaitSpec ---------------------------
EXTENDS Naturals, FiniteSets
CONSTANTS Ids, Cap
VARIABLES facts, pending, changes, active, completed, reserved, stopped, merged, rejected, status, readable, bookable
vars == <<facts, pending, changes, active, completed, reserved, stopped, merged, rejected>>
Waiting == {"WAITING_FOR_UPDATE", "WAITING_FOR_DEPENDENCIES", "WAITING_FOR_SOURCE"}
Delays == [kind : {"unread","edit","dependency","source","ready"}, delay : 0..Cap, left : 0..Cap]
TypeOK ==
    /\ facts \in [Ids -> Delays] /\ pending \in [Ids -> Delays]
    /\ changes \subseteq Ids /\ reserved \in 0..(15 * Cardinality(Ids))
    /\ active \subseteq Ids /\ completed \subseteq Ids
    /\ stopped \in BOOLEAN /\ merged \in BOOLEAN /\ rejected \in BOOLEAN
    /\ status \in [Ids -> Waiting \cup {"UNREAD","SUSPENDED","IN_PROGRESS","COMPLETED","READY"}]

\* A committed assignment always has one reservation and an eligible issue.
Reservation ==
    /\ Cardinality(active) <= 1 /\ active \cap completed = {}
    /\ reserved = 15 * Cardinality(active \cup completed)
    /\ \A i \in active \cup completed : facts[i].kind = "ready"
    /\ merged => active # {}

\* The exposed status, retry evidence and work records must agree.
Consistent ==
    /\ rejected => stopped
    /\ \A i \in Ids :
        /\ (status[i] = "COMPLETED") = (i \in completed)
        /\ (status[i] = "SUSPENDED") = (stopped /\ i \notin completed)
        /\ (status[i] = "IN_PROGRESS") = (~stopped /\ i \in active)
        /\ facts[i].left <= facts[i].delay
        /\ (facts[i].delay > 0) = (facts[i].kind \in {"edit","dependency","source"})
        /\ ~stopped /\ i \notin completed \cup active =>
            status[i] = CASE facts[i].kind = "edit" -> "WAITING_FOR_UPDATE"
                          [] facts[i].kind = "dependency" -> "WAITING_FOR_DEPENDENCIES"
                          [] facts[i].kind = "source" -> "WAITING_FOR_SOURCE"
                          [] facts[i].kind = "unread" -> "UNREAD"
                          [] OTHER -> "READY"

\* Other waiting issues must not prevent a fresh read or block an eligible choice.
Available ==
    ~stopped /\ active = {} =>
        /\ \A i \in Ids \ completed :
            facts[i].left = 0 /\ pending[i].kind = "unread" => i \in readable
        /\ (\A i \in Ids \ completed : facts[i].left > 0 \/ pending[i].kind # "unread") =>
            \A i \in Ids : pending[i].kind = "ready" => i \in bookable

\* A cached exclusion may never authorize a reservation. Stop bars new work, not settlement.
SafeStep ==
    /\ completed \subseteq completed'
    /\ stopped => stopped' /\ active' \subseteq active /\ (merged' => merged)
    /\ ((\E i \in Ids : pending[i].kind # "unread") /\ (facts' # facts \/ active' # active)) =>
        \A i \in Ids :
            /\ pending'[i].kind = "unread"
            /\ IF i \notin completed /\ facts[i].left = 0
               THEN pending[i].kind # "unread" /\ facts'[i] = pending[i]
               ELSE facts'[i] = facts[i]
    /\ \A i \in Ids :
        /\ (i \in active' \ active) => ~stopped /\ pending[i].kind = "ready" /\ facts[i].left = 0
        /\ (i \in completed' \ completed) => i \in active /\ merged
        /\ facts[i].left > 0 => pending'[i].kind = "unread" /\ facts'[i].kind = facts[i].kind
                                /\ facts'[i].delay = facts[i].delay /\ facts'[i].left <= facts[i].left
        /\ (pending[i].kind = "unread" /\ pending'[i].kind # "unread") =>
             i \notin completed /\ active = {} /\ ~stopped /\ facts[i].left = 0
        /\ pending'[i].kind \in {"edit","source","dependency"} =>
            LET twice == 2 * facts[i].delay IN
            pending'[i].delay = IF i \in changes' THEN 1 ELSE IF twice < Cap THEN twice ELSE Cap
        /\ pending'[i].left = pending'[i].delay
        /\ (facts'[i].kind # facts[i].kind /\ facts'[i].delay > 0) => facts'[i].delay = 1
Safety == [][SafeStep]_vars
=============================================================================
