---------------------------- MODULE MCIssueWait ----------------------------
EXTENDS IssueWait
S == INSTANCE IssueWaitSpec WITH
    status <- [i \in Ids |-> State(i)],
    readable <- {i \in Ids : ENABLED Fetch(i, "ready", TRUE)},
    bookable <- {i \in Ids : ENABLED Commit(i)}
TypeOK == S!TypeOK
Reservation == S!Reservation
Consistent == S!Consistent
Available == S!Available
Safety == S!Safety
=============================================================================
