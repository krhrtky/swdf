--------------------------- MODULE FactorySpots -----------------------------
EXTENDS MCFactory
CONSTANTS publicTest, a
NoOldPass == (attempt = 2 /\ passed[publicTest] = 1) => phase # "PUBLISHED"
LostIsUnknown == (remote = "lost" /\ phase # "ISSUED") => phase = "UNKNOWN"
NoSendAfterStop == (phase = "PUBLISHED" /\ "policy" \notin fresh) => ~ENABLED Issue(a)
WrongParentBlocked == proof.parents = <<"other">> => phase = "HELD"
NoStaleEvidence == (phase = "PUBLISHED" /\ "evidence" \notin fresh) => ~ENABLED Issue(a)
=============================================================================
