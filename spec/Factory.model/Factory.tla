------------------------------- MODULE Factory -------------------------------
EXTENDS Naturals, Sequences
\* synth: 1 accepted order, distinct immutable heads per attempt, one PR.
\* synth: A positive receipt is authentic. The JSON contract refines its meaning.
\* synth: One irreversible change per ref suffices because a mismatch invalidates the run.
\* synth: GitHub enforces strict up-to-date and expected head. No retarget/bypass.
\* synth: The durable send right can be lost. A worker restart cannot recreate it.
CONSTANTS Checks, Workers, Mutants, Limit
VARIABLES phase, attempt, passed, fresh, readers, sends, remote, proof
vars == <<phase, attempt, passed, fresh, readers, sends, remote, proof>>
\* synth: profile includes spec, tests, verifier, dependencies and environment.
\* synth: evidence includes the authenticated reports and control results.
\* synth: Certification.Valid supplies the certification part of policy at each write.
Inputs == {"base", "head", "policy", "profile", "evidence"}
Outcomes == {"detected", "survived", "wrongReason", "unknown", "missing"}
Parents == {<<"base">>, <<"other">>, <<"base", "other">>}
Init ==
    /\ phase = "VERIFY" /\ attempt = 1
    /\ proof = [attemptId |-> 0, normal |-> FALSE, results |-> [m \in Mutants |-> "missing"], parents |-> <<>>]
    /\ passed = [c \in Checks |-> 0]
    /\ fresh = Inputs /\ readers = {} /\ sends = 0 /\ remote = "none"

\* synth: Out-of-order positive reports cannot overwrite newer attempts.
Report(c, a) ==
    /\ phase = "VERIFY" /\ a = attempt /\ passed[c] # a
    /\ passed' = [passed EXCEPT ![c] = a]
    /\ UNCHANGED <<phase, attempt, fresh, readers, sends, remote, proof>>

\* synth: Repair before publication keeps the evidence history for audit.
Repair ==
    /\ phase = "VERIFY" /\ attempt < Limit
    /\ \E c \in Checks : passed[c] # attempt
    /\ attempt' = attempt + 1
    /\ UNCHANGED <<phase, passed, fresh, readers, sends, remote, proof>>

\* synth: Abstract successful publication and collection of independent GitHub checks.
Publish ==
    /\ phase = "VERIFY" /\ fresh = Inputs
    /\ \A c \in Checks : passed[c] = attempt
    /\ proof' \in [attemptId : 1..attempt, normal : BOOLEAN,
                    results : [Mutants -> Outcomes], parents : Parents]
    /\ phase' = IF /\ proof'.normal
                   /\ proof'.attemptId = attempt
                   /\ \A m \in Mutants : proof'.results[m] = "detected"
                   /\ proof'.parents = <<"base">>
                THEN "PUBLISHED" ELSE "HELD"
    /\ UNCHANGED <<attempt, passed, fresh, readers, sends, remote>>

\* synth: Several workers can hold the same old eligibility observation.
Read(w) ==
    /\ phase = "PUBLISHED" /\ w \notin readers /\ fresh = Inputs
    /\ readers' = readers \cup {w}
    /\ UNCHANGED <<phase, attempt, passed, fresh, sends, remote, proof>>

\* synth: The local CAS cannot see a remote move after Read. Known revocations clear policy.
Issue(w) ==
    /\ phase = "PUBLISHED" /\ w \in readers /\ "policy" \in fresh
    /\ {"profile", "evidence"} \subseteq fresh
    /\ phase' = "ISSUED" /\ sends' = sends + 1 /\ remote' = "flight"
    /\ readers' = readers \ {w}
    /\ UNCHANGED <<attempt, passed, fresh, proof>>

\* synth: A protected ref can move even after the last local read.
Invalidate(i) ==
    /\ phase # "HELD" /\ i \in fresh /\ remote \in {"none", "flight"}
    /\ fresh' = fresh \ {i}
    /\ UNCHANGED <<phase, attempt, passed, readers, sends, remote, proof>>

\* synth: Policy withdrawal does not recall a request already handed off.
Apply ==
    /\ remote = "flight" /\ {"base", "head"} \subseteq fresh
    /\ remote' = "applied"
    /\ UNCHANGED <<phase, attempt, passed, fresh, readers, sends, proof>>

\* synth: No evidence of execution, including a crash before sending.
Lose ==
    /\ remote = "flight" /\ remote' = "lost"
    /\ UNCHANGED <<phase, attempt, passed, fresh, readers, sends, proof>>

\* synth: Definitive refusal is distinguishable from losing the reply.
Deny ==
    /\ remote = "flight" /\ remote' = "denied"
    /\ UNCHANGED <<phase, attempt, passed, fresh, readers, sends, proof>>

\* synth: A missing reply changes local knowledge only.
Timeout ==
    /\ phase = "ISSUED" /\ phase' = "UNKNOWN"
    /\ UNCHANGED <<attempt, passed, fresh, readers, sends, remote, proof>>

\* synth: Matched authoritative merge record or definitive rejection.
Observe ==
    /\ phase \in {"ISSUED", "UNKNOWN"} /\ remote \in {"applied", "denied"}
    /\ phase' = IF remote = "applied" THEN "MERGED" ELSE "HELD"
    /\ UNCHANGED <<attempt, passed, fresh, readers, sends, remote, proof>>

\* synth: Any unresolved local problem before the merge intent can stop work.
Hold ==
    /\ phase \in {"VERIFY", "PUBLISHED"} /\ phase' = "HELD"
    /\ UNCHANGED <<attempt, passed, fresh, readers, sends, remote, proof>>

Next ==
    \/ \E c \in Checks, a \in 1..Limit : Report(c, a)
    \/ Repair \/ Publish
    \/ \E w \in Workers : Read(w) \/ Issue(w)
    \/ \E i \in Inputs : Invalidate(i)
    \/ Apply \/ Lose \/ Deny \/ Timeout \/ Observe \/ Hold
    \/ /\ phase \in {"MERGED", "HELD"} \/ (phase = "UNKNOWN" /\ remote = "lost")
       /\ UNCHANGED vars
Spec == Init /\ [][Next]_vars
=============================================================================
