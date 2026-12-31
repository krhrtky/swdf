------------------------------ MODULE Release ------------------------------
EXTENDS Dispatch, Sequences

\* synth: one signed order and one immutable attempt at handoff. The four
\* business writes are independent. Git object staging, pagination and real
\* credentials are adapter obligations, not extra permissions in this model.
VARIABLES live, stage, remote, issued, sent, confirmed
Network == <<live, stage, remote, issued, sent, confirmed>>
AllVars == <<Vars, Network>>
Ops == <<"createRef", "createPR", "publishStatus", "merge">>
Initial ==
    /\ Init /\ live = TRUE /\ stage = "IDLE" /\ remote = "NONE"
    /\ issued = <<>> /\ sent = <<>> /\ confirmed = <<>>

\* synth: approval and evaluation are the Dispatch actions. Once handed off,
\* the only source of Confirm is a fresh read of the remote result below.
Local ==
    /\ IF phase = "HANDED_OFF"
       THEN Read \/ \E c \in Clients, d \in Digests, ok \in BOOLEAN : Submit(c,d,ok)
       ELSE Next
    /\ UNCHANGED Network

\* synth: read, atomic consumption and network transmission are separate.
\* live abstracts the joint R08/R13-R16 decision. An observed loss of
\* eligibility permanently fences this order, even if the inputs later return.
Prepare ==
    /\ phase = "HANDED_OFF" /\ live /\ stage = "IDLE" /\ Len(confirmed) < Len(Ops)
    /\ stage' = "PREPARED"
    /\ UNCHANGED <<Vars, live, remote, issued, sent, confirmed>>

Revoke ==
    /\ phase \in {"HANDED_OFF","MERGED"} \cup Outcomes /\ live
    /\ live' = FALSE
    /\ UNCHANGED <<Vars, stage, remote, issued, sent, confirmed>>

Claim ==
    /\ stage = "PREPARED" /\ live
    /\ issued' = Append(issued, Ops[Len(confirmed)+1])
    /\ stage' = "CLAIMED"
    /\ UNCHANGED <<Vars, live, remote, sent, confirmed>>

Transmit ==
    /\ stage = "CLAIMED" /\ live
    /\ sent' = Append(sent, Ops[Len(confirmed)+1])
    /\ stage' = "FLIGHT" /\ remote' = "PENDING"
    /\ UNCHANGED <<Vars, live, issued, confirmed>>

\* synth: a crash before send, a lost reply or an unreadable result.
\* Losing the local reply does not cancel a request already in flight.
Uncertain ==
    /\ stage \in {"CLAIMED","FLIGHT"}
    /\ stage' = "UNKNOWN"
    /\ UNCHANGED <<Vars, live, remote, issued, sent, confirmed>>

Resolve ==
    /\ remote = "PENDING"
    /\ remote' \in {"APPLIED","DENIED","CONFLICT","DROPPED"}
    /\ UNCHANGED <<Vars, live, stage, issued, sent, confirmed>>

\* synth: APPLIED means a fresh, unique match to the issued operation.
\* For merge this includes the PR, actor, parents, tree and ancestry in R10.
\* HTTP success alone, a 404 or absence of evidence cannot supply this event.
Record ==
    /\ stage \in {"FLIGHT","UNKNOWN"} /\ remote = "APPLIED"
    /\ confirmed' = Append(confirmed, Ops[Len(confirmed)+1])
    /\ IF Len(confirmed') = Len(Ops) THEN Confirm(attempt, TRUE) ELSE UNCHANGED Vars
    /\ stage' = "IDLE" /\ remote' = "NONE"
    /\ UNCHANGED <<live, issued, sent>>

Stop ==
    /\ stage \in {"FLIGHT","UNKNOWN"} /\ remote \in {"DENIED","CONFLICT"}
    /\ stage' = IF remote = "DENIED" THEN "HELD" ELSE "INCIDENT"
    /\ live' = IF remote = "CONFLICT" THEN FALSE ELSE live
    /\ UNCHANGED <<Vars, remote, issued, sent, confirmed>>

Fenced ==
    /\ ~live /\ phase = "HANDED_OFF" /\ stage \in {"IDLE","PREPARED"}
    /\ stage' = "HELD"
    /\ UNCHANGED <<Vars, live, remote, issued, sent, confirmed>>

Advance == Local \/ Prepare \/ Revoke \/ Claim \/ Transmit \/ Uncertain
           \/ Resolve \/ Record \/ Stop \/ Fenced
=============================================================================
