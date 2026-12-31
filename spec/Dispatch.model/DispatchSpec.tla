---------------------------- MODULE DispatchSpec ----------------------------
EXTENDS Naturals
VARIABLES phase, digest, attempt, proof, handoffs, merge, observed, input

Durable == <<phase, digest, attempt, proof, handoffs, merge, observed>>
State == <<Durable, input>>
Outcomes == {"OBSERVED", "UNMET", "INCONCLUSIVE"}
Integrated == phase \in Outcomes \cup {"MERGED"}
Delivered == Integrated \/ phase = "HANDED_OFF"

\* One key has at most one digest and at most three attempts.
Bounded ==
    /\ phase \in Outcomes \cup {"EMPTY", "READY", "CHECKING", "HELD", "HANDED_OFF", "MERGED"}
    /\ attempt \in 0..3
    /\ (phase = "EMPTY") = (digest = 0)
    /\ (phase # "EMPTY" => digest \in {1, 2})
    /\ (phase = "READY" => attempt < 3)
    /\ (phase = "CHECKING" => attempt > 0)

\* Only a verified approval can open the first trial.
Approval == [][
    (phase = "EMPTY" /\ phase' # "EMPTY") =>
        /\ input'.client # 0 /\ input'.approved /\ input'.reply = "NEW"
        /\ digest' = input'.requested
        /\ phase' = "READY" /\ attempt' = 0 /\ handoffs' = 0
]_State

\* Resubmission cannot replace the first order, start a new trial, or undo a decision.
Idempotent == [][
    /\ (digest # 0 => digest' = digest)
    /\ (input'.client # 0 =>
          IF digest = 0 THEN
              IF input'.approved THEN phase' = "READY"
              ELSE input'.reply = "REFUSED" /\ UNCHANGED Durable
          ELSE
              /\ UNCHANGED Durable
              /\ input'.reply = IF input'.requested = digest THEN "EXISTING" ELSE "KEY_CONFLICT")
]_State

\* Each new trial starts from READY and increments the number only once.
Trial == [][
    IF attempt' # attempt THEN phase = "READY" /\ phase' = "CHECKING" /\ attempt' = attempt + 1
    ELSE phase' = "CHECKING" => phase = "CHECKING"
]_State

\* The one handoff must have a complete receipt for this very attempt.
Once == handoffs = (IF Delivered THEN 1 ELSE 0)
CurrentProof == Delivered =>
    /\ attempt > 0 /\ proof.version = attempt /\ proof.result = "PASS" /\ proof.complete

\* Incomplete, stale, repeated or ineffective checks stop the job.
Decision == [][
    (phase = "CHECKING" /\ phase' # phase) =>
        IF ~proof'.complete \/ proof'.version # attempt THEN phase' = "HELD"
        ELSE IF proof'.result = "PASS" THEN phase' = "HANDED_OFF"
        ELSE IF proof'.result = "FAIL" /\ attempt < 3 THEN phase' = "READY"
        ELSE phase' = "HELD"
]_State

\* Integration evidence survives the outcome. Neither can come from another attempt.
MergeEvidence == IF Integrated THEN merge.verified /\ merge.version = attempt
                 ELSE ~merge.verified /\ merge.version = 0
Version == IF phase \in Outcomes THEN observed = attempt /\ observed > 0 ELSE observed = 0
Order == [][
    /\ (handoffs' > handoffs => phase = "CHECKING" /\ phase' = "HANDED_OFF")
    /\ (merge'.verified /\ ~merge.verified => phase = "HANDED_OFF" /\ phase' = "MERGED")
    /\ (observed' > observed => phase = "MERGED" /\ phase' \in Outcomes)
    /\ (phase = "HANDED_OFF" => phase' \in {"MERGED", "HANDED_OFF"})
    /\ (phase = "MERGED" => phase' \in Outcomes \cup {"MERGED"})
    /\ (phase \in Outcomes \cup {"HELD"} => UNCHANGED Durable)
]_State
=============================================================================
