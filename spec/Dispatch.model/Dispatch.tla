------------------------------ MODULE Dispatch ------------------------------
EXTENDS Naturals
CONSTANT Clients

\* synth: One key K, two possible digests, three attempts. Crashes between
\* local transactions preserve the durable row. No network action is atomic
\* with a local commit. Clients have already passed read authorization.
\* synth: approved represents a valid R01 signature, scope and generation.
\* Reports abstract the independent oracle. complete includes case coverage,
\* controls and authentication. The candidate version abstracts (K,D,P,a,H,T).
\* synth: Confirm imports R10 evidence, never the raw merge response.
\* Clock accuracy, oracle correctness, SQL and remote effects are assumptions.
\* input is a transient call and reply. Only Row survives a restart.
VARIABLES phase, digest, attempt, proof, handoffs, merge, observed, input

Row == <<phase, digest, attempt, proof, handoffs, merge, observed>>
Vars == <<Row, input>>
Visible == <<phase, attempt, handoffs>>
Digests == {1, 2}
Reports == {"PASS", "FAIL", "UNKNOWN", "SURVIVED", "REPEATED"}
Outcomes == {"OBSERVED", "UNMET", "INCONCLUSIVE"}
NoCall == [client |-> 0, requested |-> 0, approved |-> FALSE, reply |-> "NONE"]
NoProof == [version |-> 0, result |-> "NONE", complete |-> FALSE]
NoMerge == [version |-> 0, verified |-> FALSE]

\* synth: An absent record conveys no authority.
Init ==
    /\ phase = "EMPTY"
    /\ digest = 0 /\ attempt = 0 /\ proof = NoProof
    /\ handoffs = 0 /\ merge = NoMerge /\ observed = 0 /\ input = NoCall

\* synth: The first committed insert wins. Retries return the original row
\* even after expiry. Refusal never becomes permission to start.
Submit(c, d, approved) ==
    /\ input' = [client |-> c, requested |-> d, approved |-> approved, reply |->
         IF phase = "EMPTY" THEN (IF approved THEN "NEW" ELSE "REFUSED")
         ELSE IF d = digest THEN "EXISTING" ELSE "KEY_CONFLICT"]
    /\ IF phase = "EMPTY" /\ approved
       THEN /\ phase' = "READY" /\ digest' = d
            /\ UNCHANGED <<attempt, proof, handoffs, merge, observed>>
       ELSE UNCHANGED Row

\* synth: A successful preflight reserves the trial before a Codex call.
Start ==
    /\ phase = "READY" /\ attempt < 3
    /\ phase' = "CHECKING" /\ attempt' = attempt + 1
    /\ proof' = NoProof /\ input' = NoCall
    /\ UNCHANGED <<digest, handoffs, merge, observed>>

\* synth: A failed baseline never spends a trial. Expiry wins if committed first.
Hold ==
    /\ phase' = "HELD" /\ input' = NoCall
    /\ UNCHANGED <<digest, attempt, proof, handoffs, merge, observed>>
RejectBase == phase = "READY" /\ Hold
Expire == phase \in {"READY", "CHECKING"} /\ Hold

\* synth: Receipt verification and internal handoff share one transaction.
\* FAIL means a reproducible, repairable candidate failure only.
Decide(a, result, complete) ==
    /\ phase = "CHECKING"
    /\ proof' = [version |-> a, result |-> result, complete |-> complete]
    /\ phase' = IF a # attempt \/ ~complete THEN "HELD"
                ELSE CASE result = "PASS" -> "HANDED_OFF"
                       [] result = "FAIL" /\ attempt < 3 -> "READY"
                       [] OTHER -> "HELD"
    /\ handoffs' = IF phase' = "HANDED_OFF" THEN handoffs + 1 ELSE handoffs
    /\ input' = NoCall
    /\ UNCHANGED <<digest, attempt, merge, observed>>

\* synth: The publishing protocol owns uncertainty, denial and incidents.
\* Only independently confirmed integration can open observation.
Confirm(a, verified) ==
    /\ phase = "HANDED_OFF"
    /\ IF a = attempt /\ verified
       THEN /\ phase' = "MERGED" /\ merge' = [version |-> a, verified |-> verified]
            /\ UNCHANGED <<digest, attempt, proof, handoffs, observed>>
       ELSE UNCHANGED Row
    /\ input' = NoCall

\* synth: Commit a single outcome for the integrated version. Violations
\* reported later belong to the separate factory suspension protocol.
Observe(a, outcome) ==
    /\ phase = "MERGED"
    /\ IF a = attempt
       THEN /\ phase' = outcome /\ observed' = a
            /\ UNCHANGED <<digest, attempt, proof, handoffs, merge>>
       ELSE UNCHANGED Row
    /\ input' = NoCall

\* synth: A read, a restart or replay can leave all recorded values intact.
Read == UNCHANGED Vars
Next ==
    \/ \E c \in Clients, d \in Digests, ok \in BOOLEAN : Submit(c, d, ok)
    \/ Start \/ RejectBase \/ Expire
    \/ \E a \in 1..3, r \in Reports, full \in BOOLEAN : Decide(a, r, full)
    \/ \E a \in 1..3, ok \in BOOLEAN : Confirm(a, ok)
    \/ \E a \in 1..3, o \in Outcomes : Observe(a, o)
    \/ Read
=============================================================================
