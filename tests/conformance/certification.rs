use super::{check, example, quint_set};
use anyhow::Result;
use serde_json::json;
use std::fmt::Write;
use swdf::contract::healthy;

#[test]
#[ignore = "requires Quint 0.35.1"]
fn qualification_and_monitor_deadlines_match_quint() -> Result<()> {
    let mut body = String::from(
        r#"
      import Certification(environment = "all") as C from "./Certification"
      action sample(t: int, beat: int, g: int, jobStatus: str, defects: Set[str]): bool = all {
        C::recorded' = "HEALTHY", C::generation' = g, C::now' = t, C::heartbeat' = beat,
        C::job' = jobStatus, C::faults' = defects,
        C::prepared' = false, C::sent' = 0, C::applied' = 0, C::observed' = 0
      }
    "#,
    );
    let snapshot = example();
    let order = &snapshot["order"];
    let config = &snapshot["plan"]["qualification"]["configDigest"];
    let q = json!({
        "generation":1, "changeClass":"navigation", "configDigest":config,
        "issuedAt":100, "expiresAt":104, "maxGap":2,
        "schedule":[{"id":"check","start":101,"deadline":103}]
    });
    let run = json!({"id":"check", "configDigest":config, "generation":1, "trigger":"SCHEDULED",
        "completedAt":101,"authenticated":true,"verdict":"PASS"});
    let mut count = 0;
    for now in 1..=4 {
        for beat in 1..=now.min(3) {
            for mask in 0..32 {
                let generation = 1 + (mask & 1);
                let complete = mask & 2 != 0;
                let faults = ["clock", "scope", "evidence"]
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, fault)| (mask & (4 << i) != 0).then_some(fault))
                    .collect::<Vec<_>>();
                let h = json!({
                    "repo":order["repo"], "target":order["target"], "state":"HEALTHY",
                    "changeClass":if faults.contains(&"scope") { "other" } else { "navigation" },
                    "configDigest":config, "generation":generation, "now":100 + now, "monitorAt":100 + beat,
                    "trustedClock":!faults.contains(&"clock"), "evidenceAuthenticated":!faults.contains(&"evidence"),
                    "runs":if complete { json!([run]) } else { json!([]) }
                });
                let observed = healthy(order, &q, &h);
                let job = if complete { "current" } else { "pending" };
                writeln!(
                    body,
                    r#"run compareTime{now}_beat{beat}_mask{mask}Test =
                  sample({now},{beat},{generation},"{job}",{}).expect(C::Valid == {observed})"#,
                    quint_set(&faults)
                )?;
                count += 1;
            }
        }
    }
    assert_eq!(count, 288);
    check(&["domain/factory/Certification.qnt"], &body, count)?;
    Ok(())
}
