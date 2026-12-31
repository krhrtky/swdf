--------------------------- MODULE ReleaseSpec -----------------------------
EXTENDS Naturals, Sequences
VARIABLES phase, attempt, proof, handoffs, merge, live, stage, remote, issued, sent, confirmed

State == <<phase, attempt, proof, handoffs, merge, live, stage, remote, issued, sent, confirmed>>
Required == <<"createRef", "createPR", "publishStatus", "merge">>
Prefix(a,b) == Len(a) <= Len(b) /\ a = SubSeq(b,1,Len(a))

\* No duplicate claim, reordered write, invented send or skipped read.
Ordered ==
    /\ Prefix(issued,Required) /\ Prefix(sent,issued) /\ Prefix(confirmed,sent)
    /\ Len(issued) <= Len(confirmed) + 1
    /\ Len(issued) > 0 => handoffs = 1 /\ proof.version = attempt /\ proof.complete /\ proof.result = "PASS"

\* No merged state or outcome without independent confirmation of all writes.
Applied ==
    /\ (phase \in {"MERGED","OBSERVED","UNMET","INCONCLUSIVE"}) = (confirmed = Required)
    /\ (confirmed = Required => merge.verified /\ merge.version = attempt)

\* Rights and calls can only grow one at a time, from a live current decision.
Authorized == [][
    /\ Prefix(issued,issued') /\ Prefix(sent,sent') /\ Prefix(confirmed,confirmed')
    /\ (~live => ~live')
    /\ (issued' # issued =>
          live /\ stage = "PREPARED" /\ phase = "HANDED_OFF" /\ issued = confirmed /\
          Len(issued') = Len(issued) + 1 /\ UNCHANGED <<sent,confirmed>>)
    /\ (sent' # sent =>
          live /\ stage = "CLAIMED" /\ sent' = issued /\ UNCHANGED <<issued,confirmed>>)
    /\ (confirmed' # confirmed =>
          remote = "APPLIED" /\ confirmed' = sent /\ UNCHANGED <<issued,sent>>)
]_State

\* Recovery performs only reads until the outstanding request is resolved.
NoResend == [][
    /\ (stage = "UNKNOWN" =>
          UNCHANGED <<issued,sent>> /\ (remote \notin {"APPLIED","DENIED","CONFLICT"} => stage' = stage))
    /\ (stage \in {"HELD","INCIDENT"} => UNCHANGED <<stage,issued,sent,confirmed>>)
    /\ (stage' = "INCIDENT" => remote = "CONFLICT" /\ ~live')
    /\ (stage' = "HELD" => remote = "DENIED" \/ (remote = "NONE" /\ ~live))
    /\ (stage \in {"FLIGHT","UNKNOWN"} /\ stage' \notin {"FLIGHT","UNKNOWN"} =>
          CASE remote = "CONFLICT" -> stage' = "INCIDENT"
            [] remote = "DENIED" -> stage' = "HELD"
            [] remote = "APPLIED" -> stage' = "IDLE" /\ confirmed' = sent
            [] OTHER -> FALSE)
]_State
=============================================================================
