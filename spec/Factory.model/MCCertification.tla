--------------------------- MODULE MCCertification ---------------------------
EXTENDS Certification
Intent == INSTANCE CertificationSpec
CertType == Intent!CertType
Certified == Intent!Certified
Monitored == Intent!Monitored
NoRevival == Intent!NoRevival
UnknownOnLapse ==
    (recorded \in {"HEALTHY", "DEGRADED"} /\
     (now = 4 \/ heartbeat + 2 <= now \/ (now >= 3 /\ job # "current") \/
      "clock" \in faults \/ "evidence" \in faults)) => Health = "UNKNOWN"
CanReconcile == observed < applied => ENABLED Observe
=============================================================================
