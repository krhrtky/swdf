use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{env, fs, path::Path, process::Command};
use swdf::local;

fn history(dir: &Path) -> Result<Vec<String>> {
    let ledger =
        Connection::open_with_flags(dir.join("ledger.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut stmt = ledger.prepare("SELECT event,state FROM audit ORDER BY version")?;
    let mut rows = stmt.query([])?;
    let mut trace = Vec::new();
    let mut published = Vec::new();
    let mut confirmed = Vec::new();
    while let Some(row) = rows.next()? {
        let event: String = row.get(0)?;
        let state: Value = serde_json::from_slice(&row.get::<_, Vec<u8>>(1)?)?;
        let trials = state["trials"].as_array().context("trials")?;
        let a = trials.len();
        let handoffs = usize::from(!state["receipt"].is_null());
        let mut emit = |phase: &str, count: usize| {
            trace.push(format!("(\"{phase}\",{count},{handoffs})"));
        };
        match event.as_str() {
            "QUEUE" => emit("EMPTY", a),
            "ADMIT" => emit("READY", a),
            "RESERVE" => {
                if a > 1 {
                    ensure!(
                        !trials[a - 2]["failures"]
                            .as_array()
                            .context("failures")?
                            .is_empty()
                    );
                    emit("READY", a - 1);
                }
                emit("CHECKING", a);
            }
            "HANDOFF" => emit("HANDED_OFF", a),
            "SENT" | "CONFIRM" => {
                let op = state["operations"]
                    .as_array()
                    .and_then(|xs| xs.last())
                    .context("operation")?;
                let record = (
                    op["kind"].as_str().context("kind")?.to_owned(),
                    op["body"].as_str().context("body")?.to_owned(),
                );
                if event == "SENT" {
                    published.push(record)
                } else {
                    ensure!(op["confirmed"] == true);
                    confirmed.push(record);
                    if state["phase"] == "MERGED" {
                        emit("MERGED", a);
                    }
                }
            }
            "OBSERVE" => {
                ensure!(state["reports"][0]["result"] == "MET");
                emit("OBSERVED", a);
            }
            "TAKEOVER" | "LAUNCH" | "ANSWER" | "FREEZE" | "CLAIM" | "POLL_SLOT" => {}
            _ => anyhow::bail!("unexpected event {event}"),
        }
    }
    let remote =
        Connection::open_with_flags(dir.join("github.db"), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut sent = remote.prepare("SELECT kind,body FROM sends ORDER BY rowid")?;
    let writes = sent
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(
        writes.iter().map(|w| w.0.as_str()).collect::<Vec<_>>(),
        ["createRef", "createPR", "publishStatus", "merge"]
    );
    assert_eq!(published, writes);
    assert_eq!(confirmed, writes);
    Ok(trace)
}

fn replay(dir: &Path, recording: &str, expected_end: Option<usize>) -> Result<()> {
    fs::write(
        dir.join("Recorded.cfg"),
        format!(
            "CONSTANT Clients = {{1, 2}}\nCONSTANT Trace <- {recording}\n\
             INIT init\nNEXT ReplayNext\nINVARIANT Unfinished\n"
        ),
    )?;
    let out = Command::new("java")
        .current_dir(dir)
        .args(["-XX:+UseParallelGC", "-cp"])
        .arg(
            env::var_os("TLA2TOOLS_JAR")
                .context("set TLA2TOOLS_JAR to the absolute path of tla2tools.jar")?,
        )
        .args([
            "tlc2.TLC",
            "-workers",
            "1",
            "-config",
            "Recorded.cfg",
            "Recorded.tla",
        ])
        .output()?;
    let log = String::from_utf8(out.stdout)?;
    if let Some(end) = expected_end {
        let position = format!("/\\ i = {end}");
        ensure!(
            out.status.code() == Some(12)
                && log.contains("Invariant Unfinished is violated.")
                && log.lines().any(|line| line == position),
            "{log}"
        );
    } else {
        ensure!(
            out.status.success()
                && log.contains("Model checking completed. No error has been found.")
                && log.contains(" 0 states left on queue."),
            "{log}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires Quint, Apalache, Java 21 and TLA2TOOLS_JAR"]
fn a16_sqlite_trace_reaches_the_outcome_only_after_merge() -> Result<()> {
    let dir = tempfile::tempdir()?;
    local::run(dir.path(), &local::demo_answers())?;
    let outcome = local::follow_up(dir.path(), 100, 0, true)?;
    assert_eq!(outcome["outcome"], "OBSERVED");
    let trace = history(dir.path())?;
    assert_eq!(trace.len(), 8);
    assert_eq!(trace[6], "(\"MERGED\",2,1)");

    let work = tempfile::tempdir()?;
    for name in ["Dispatch.qnt", "Replay.qnt"] {
        fs::copy(
            Path::new("domain/models/Dispatch.model").join(name),
            work.path().join(name),
        )?;
    }
    let model = work.path().join("Recorded.qnt");
    fs::write(
        &model,
        format!(
            r#"module Recorded {{
  import Replay.* from "./Replay"
  export Replay.*
  pure val Complete = [{}]
  pure val WithoutMerge = Complete.slice(0, 6).append(Complete.nth(7))
}}
"#,
            trace.join(",")
        ),
    )?;
    let status = Command::new("sh")
        .arg("tools/compile.sh")
        .arg(work.path())
        .arg(model)
        .status()?;
    ensure!(status.success(), "Quint compilation failed: {status}");
    replay(work.path(), "Complete", Some(trace.len()))?;
    replay(work.path(), "WithoutMerge", None)
}
