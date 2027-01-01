use super::{check, quint_set};
use anyhow::{Context, Result};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    fmt::Write,
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use swdf::discovery::scan;

#[test]
#[ignore = "requires Quint 0.35.1"]
fn discovery_commit_and_recommendation_match_quint() -> Result<()> {
    let mut body = String::from("import Discovery.* from \"./Discovery\"\n");
    let mut policy: Value = serde_json::from_str(include_str!(
        "../../domain/discovery/discovery.example.json"
    ))?;
    policy["rules"][0]["limit"] = json!(5);
    let max_age = policy["maxAgeSeconds"].as_u64().context("maxAgeSeconds")?;
    let manifest = ["a", "b", "c"];
    let expected = manifest.map(|id| json!({"id":id,"revision":1}));
    for case in 0..96 {
        let impact = [4, 5, 6][case / 32];
        let [complete, consistent, fresh, reproduced, control] =
            [1, 2, 4, 8, 16].map(|mask| case & mask != 0);
        let dir = tempfile::tempdir()?;
        let config = dir.path().join("config.json");
        let state = dir.path().join("state");
        fs::write(&config, policy.to_string())?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let through = if fresh { now } else { now - max_age };
        let ids = &manifest[..if complete { 3 } else { 2 }];
        let mut records = ids.iter().map(|id| json!({
            "id":id, "revision":1, "issuer":"analytics", "occurredAt":through, "rule":"pager",
            "event":{"type":"metric","origin":id,"windowStart":through-1,"samples":100,
                "failures":if *id == "a" { impact } else { 0 }}
        })).collect::<Vec<_>>();
        let mut duplicate = records[0].clone();
        if !consistent {
            duplicate["issuer"] = json!("another");
        }
        records.push(duplicate);
        let metrics = json!({
            "source":"metrics","through":through,"complete":true,
            "expected":expected,
            "records":records
        });
        let checks = json!({
            "source":"checks","through":now,"complete":true,
            "expected":[{"id":"probe","revision":1}],
            "records":[{"id":"probe","revision":1,"issuer":"verifier","occurredAt":now,
                "rule":"pager","event":{"type":"probe","base":policy["base"],
                    "reproduced":reproduced,"controlPassed":control}}]
        });
        fs::write(dir.path().join("metrics.json"), metrics.to_string())?;
        fs::write(dir.path().join("checks.json"), checks.to_string())?;
        let result = scan(&state, &config)?;
        let db = Connection::open(state.join("patrol.db"))?;
        let saved = db
            .prepare("SELECT id FROM records WHERE source='metrics'")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let finished = result["finishedAt"].as_u64().context("finishedAt")?;
        let deadline = (through + max_age).min(result["deadline"].as_u64().context("deadline")?);
        let ready = result["status"] == "READY";
        let proposed = result["candidates"][0]["detail"]["recommendation"] == "PROPOSE";
        if ready {
            let decision = if proposed {
                json!({"SELECT":"pager"})
            } else {
                json!("IDLE")
            };
            assert_eq!(result["selection"]["decision"], decision, "case {case}");
        } else {
            assert_eq!(result["status"], "HELD", "case {case}");
            assert!(result["selection"].is_null(), "case {case}");
        }
        let received = quint_set(ids);
        let inputs = format!("{received}, {consistent}, {finished}, {deadline}");
        let persisted = quint_set(&saved);
        writeln!(
            body,
            r#"
            run compareDiscovery{case}Test = assert(and {{
                canCommit({inputs}) == {ready},
                persist(Set(), {inputs}) == {persisted},
                ({consistent} and {finished} < {deadline} and
                  recommend({received}, {impact}, 5, {reproduced}, {control})) == {proposed}
            }})"#
        )?;
    }
    check(&["domain/discovery/Discovery.qnt"], &body, 96)?;
    Ok(())
}
