------------------------------- MODULE Replay -------------------------------
EXTENDS Dispatch, Sequences
VARIABLE i

ReplayInit(trace) ==
    /\ Len(trace) > 0
    /\ i = 1 /\ Init /\ Visible = trace[1]

ReplayNext(trace) ==
    \/ /\ i < Len(trace)
       /\ Next
       /\ i' = i + 1 /\ Visible' = trace[i']
    \/ UNCHANGED <<Vars, i>>
=============================================================================
