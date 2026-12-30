---------------------------- MODULE Certification ----------------------------
EXTENDS Naturals, Sequences
\* synth: One immutable request pinned to generation 1; a reissue can only be generation 2.
\* synth: Time is relative to the certificate. One scheduled job and one independent monitor.
\* synth: "previous" also represents a manual or wrong-version run, never the required run.
\* synth: R01-R14 are satisfied. Each Issue consumes one right, independently of the reply.
VARIABLES recorded, generation, now, heartbeat, job, faults, prepared, sent, applied, observed
clockVars == <<recorded, generation, now, heartbeat, job, faults>>
operations == <<prepared, sent, applied, observed>>
vars == <<clockVars, operations>>
Writes == <<"createRef", "createPR", "publishStatus", "merge">>
Failures == {"clock", "scope", "evidence"}
Init ==
    /\ recorded = "UNQUALIFIED" /\ generation = 0
    /\ now = 0 /\ heartbeat = 0 /\ job = "pending" /\ faults = {}
    /\ prepared = FALSE /\ sent = 0 /\ applied = 0 /\ observed = 0

\* synth: A silent monitor cannot update the ledger. The sender computes Health itself.
Health ==
    CASE recorded \in {"SUSPENDED", "UNQUALIFIED", "REQUALIFYING"} -> recorded
      [] OTHER -> IF \/ now >= 4
                     \/ now >= heartbeat + 2
                     \/ (now >= 3 /\ job # "current")
                     \/ "clock" \in faults \/ "evidence" \in faults
                  THEN "UNKNOWN" ELSE recorded
Valid ==
    /\ Health = "HEALTHY" /\ heartbeat >= 1
    /\ generation = 1 /\ "scope" \notin faults

BeginQualification ==
    /\ Health \in {"UNQUALIFIED", "UNKNOWN", "DEGRADED", "SUSPENDED"}
    /\ generation < 2
    /\ recorded' = "REQUALIFYING" /\ generation' = generation + 1
    /\ UNCHANGED <<now, heartbeat, job, faults, operations>>

\* synth: Grant abstracts a successful independent reassessment and maintainer approval.
Grant ==
    /\ recorded = "REQUALIFYING"
    /\ recorded' = "HEALTHY" /\ now' = 0 /\ heartbeat' = 0
    /\ job' = "pending" /\ faults' = {}
    /\ UNCHANGED <<generation, operations>>

Tick ==
    /\ recorded \in {"HEALTHY", "DEGRADED"} /\ now < 4
    /\ now' = now + 1
    /\ UNCHANGED <<recorded, generation, heartbeat, job, faults, operations>>

Report ==
    /\ Health = "HEALTHY" /\ heartbeat < now
    /\ heartbeat' = now
    /\ UNCHANGED <<recorded, generation, now, job, faults, operations>>

Finish ==
    /\ Health = "HEALTHY" /\ now \in 1..2 /\ job # "current"
    /\ job' \in {"current", "previous"} \ {job}
    /\ UNCHANGED <<recorded, generation, now, heartbeat, faults, operations>>

Fail(f) ==
    /\ recorded \in {"HEALTHY", "DEGRADED"} /\ f \notin faults
    /\ faults' = faults \cup {f}
    /\ UNCHANGED <<recorded, generation, now, heartbeat, job, operations>>

Stop ==
    /\ recorded \in {"HEALTHY", "DEGRADED", "UNKNOWN"}
    /\ recorded' \in {"SUSPENDED", "DEGRADED"} \ {recorded}
    /\ (recorded # "HEALTHY" => recorded' = "SUSPENDED")
    /\ UNCHANGED <<generation, now, heartbeat, job, faults, operations>>

\* synth: Even restoring all observations and rolling back the clock cannot undo a lapse.
RestoreInputs ==
    /\ Health = "UNKNOWN" /\ recorded # "UNKNOWN"
    /\ recorded' = "UNKNOWN"
    /\ now' = 1 /\ heartbeat' = 1 /\ job' = "current" /\ faults' = {}
    /\ UNCHANGED <<generation, operations>>

Read ==
    /\ sent = observed /\ sent < Len(Writes) /\ Valid
    /\ ~prepared /\ prepared' = TRUE
    /\ UNCHANGED <<clockVars, sent, applied, observed>>

\* A successful read may outlive its authorization. Recheck at consumption.
Issue ==
    /\ prepared /\ Valid
    /\ prepared' = FALSE /\ sent' = sent + 1
    /\ UNCHANGED <<clockVars, applied, observed>>

Apply ==
    /\ applied < sent /\ applied' = sent
    /\ UNCHANGED <<clockVars, prepared, sent, observed>>

Observe ==
    /\ observed < applied /\ observed' = applied
    /\ UNCHANGED <<clockVars, prepared, sent, applied>>

Next ==
    \/ BeginQualification \/ Grant \/ Tick \/ Report \/ Finish
    \/ \E f \in Failures : Fail(f)
    \/ Stop \/ RestoreInputs \/ Read \/ Issue \/ Apply \/ Observe
    \/ /\ generation = 2 /\ Health \in {"SUSPENDED", "UNKNOWN", "DEGRADED"}
       /\ observed = sent /\ UNCHANGED vars
Spec == Init /\ [][Next]_vars
=============================================================================
