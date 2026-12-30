-------------------------- MODULE CertificationSpec -------------------------
EXTENDS Naturals
VARIABLES recorded, generation, now, heartbeat, job, faults, prepared, sent, applied, observed
vars == <<recorded, generation, now, heartbeat, job, faults, prepared, sent, applied, observed>>
CertType ==
    /\ generation \in 0..2 /\ now \in 0..4 /\ heartbeat \in 0..now
    /\ job \in {"pending", "previous", "current"}
    /\ faults \subseteq {"clock", "scope", "evidence"}
    /\ recorded \in {"UNQUALIFIED", "REQUALIFYING", "HEALTHY", "UNKNOWN", "DEGRADED", "SUSPENDED"}
    /\ observed \in 0..applied /\ applied \in 0..sent /\ sent \in 0..4
    /\ prepared \in BOOLEAN /\ (prepared => (sent = observed /\ sent < 4))

\* R15. 有効な認定がある範囲でのみ外部書込を許す
Certified ==
    [][sent' > sent =>
        /\ recorded = "HEALTHY" /\ generation = 1 /\ faults = {}
        /\ now \in 1..3 /\ prepared /\ sent = observed /\ sent' = sent + 1]_vars

\* R16. 検査の未起動と監視自体の停止を検知する
Monitored ==
    [][sent' > sent =>
        /\ heartbeat \in 1..now /\ now \in heartbeat..(heartbeat + 1)
        /\ (now \in 3..4 => job = "current")]_vars

NoRevival ==
    [][(generation = generation' /\ recorded \in {"HEALTHY", "DEGRADED", "UNKNOWN", "SUSPENDED"}
        /\ (recorded # "HEALTHY" \/ now = 4 \/ heartbeat + 2 <= now
            \/ (now \in 3..4 /\ job # "current") \/ faults # {})) =>
        (recorded' # "HEALTHY" \/ now' = 4 \/ heartbeat' + 2 <= now'
         \/ (now' \in 3..4 /\ job' # "current") \/ faults' # {})]_vars
=============================================================================
