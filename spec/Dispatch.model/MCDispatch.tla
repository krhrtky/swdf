----------------------------- MODULE MCDispatch -----------------------------
EXTENDS Dispatch
Intended == INSTANCE DispatchSpec

Bounded == Intended!Bounded
Approval == Intended!Approval
MergeEvidence == Intended!MergeEvidence
Idempotent == Intended!Idempotent
Trial == Intended!Trial
Once == Intended!Once
CurrentProof == Intended!CurrentProof
Decision == Intended!Decision
Version == Intended!Version
Order == Intended!Order

\* Each absence claim must fail individually with a concrete trace.
NoRepair == ~(phase = "OBSERVED" /\ attempt = 2 /\ handoffs = 1)
NoThird == ~(phase = "HELD" /\ attempt = 3 /\ proof.result = "FAIL" /\
             proof.version = attempt /\ proof.complete)
NoReplay == ~(phase = "MERGED" /\ input.client = 2 /\ input.reply = "EXISTING")
NoConflict == ~(phase = "HANDED_OFF" /\ input.client = 2 /\ input.reply = "KEY_CONFLICT")
NoGap == ~(phase = "HELD" /\ proof.result = "PASS" /\
           proof.version = attempt /\ ~proof.complete)
NoUnmet == phase # "UNMET"
NoUncertain == phase # "INCONCLUSIVE"
=============================================================================
