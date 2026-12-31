------------------------------ MODULE MCRelease ----------------------------
EXTENDS MCDispatch, Release
Rights == INSTANCE ReleaseSpec
Ordered == Rights!Ordered
Applied == Rights!Applied
Authorized == Rights!Authorized
NoResend == Rights!NoResend

\* Check each negated witness separately. None is a safety requirement.
NoSuccess == ~(phase = "OBSERVED" /\ attempt = 2 /\ live /\ Len(confirmed) = 4)
NoLostMerge == ~(stage = "UNKNOWN" /\ ~live /\ remote = "APPLIED" /\
                 Len(sent) = 4 /\ Len(confirmed) = 3)
NoUnsent == ~(stage = "UNKNOWN" /\ Len(issued) = 1 /\ Len(sent) = 0)
NoIncident == ~(stage = "INCIDENT" /\ Len(sent) = 4)
NoLateMerge == [][~(stage = "UNKNOWN" /\ ~live /\ phase' = "MERGED" /\ phase # "MERGED")]_AllVars

\* A fixed successful order. Lose the reply after remote application and
\* before recording write cut. Zero selects the uninterrupted control.
Follow(cut) ==
    /\ Advance
    /\ \/ UNCHANGED AllVars
       \/ CASE phase = "EMPTY" -> Submit(1,1,TRUE)
            [] phase = "READY" -> Start
            [] phase = "CHECKING" -> Decide(1,"PASS",TRUE)
            [] phase = "MERGED" -> FALSE
            [] phase = "HANDED_OFF" /\ stage = "IDLE" -> Prepare
            [] stage = "PREPARED" -> Claim
            [] stage = "CLAIMED" -> Transmit
            [] remote = "PENDING" -> Resolve /\ remote' = "APPLIED"
            [] stage = "FLIGHT" /\ remote = "APPLIED" /\ Len(sent) = cut -> Uncertain
            [] OTHER -> Record

Direct == Follow(0)
AfterRef == Follow(1)
AfterPR == Follow(2)
AfterStatus == Follow(3)
AfterMerge == Follow(4)

\* Negated target, specified independently of the control's actual output.
NoExpectedResult ==
    ~( /\ Row = <<"MERGED", 1, 1,
                  [version |-> 1, result |-> "PASS", complete |-> TRUE], 1,
                  [version |-> 1, verified |-> TRUE], 0>>
       /\ Network = <<TRUE, "IDLE", "NONE", Rights!Required, Rights!Required, Rights!Required>> )
=============================================================================
