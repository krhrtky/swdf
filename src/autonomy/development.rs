use super::{Worker, delegation, string};
use crate::{
    candidate_git::git,
    github::{inspect_merge, now, oid},
    runner::subprocess_as,
    watch::{self, Choice, Mark, Program, Role, Stage, WaitFor},
};
use crate::{digest, ledger::Ledger};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};

mod acceptance;
mod config;
mod execution;
use super::product;
use config::{RustProfile, Target};
mod github;
mod plan;
mod probes;
mod profile;
mod repair;
mod repository;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Issue {
    Arguments,
    Input,
}

impl Issue {
    fn key(self) -> &'static str {
        match self {
            Self::Arguments => "arguments",
            Self::Input => "input",
        }
    }
}

fn select(measured: &Value) -> Result<Option<Issue>> {
    ensure!(measured["controls"] == 5, "CONTROLS");
    let args = measured["arguments"].as_u64().context("ARGUMENTS")?;
    let input = measured["input"].as_u64().context("INPUT")?;
    ensure!(args <= 9 && input <= 6, "MEASURE");
    Ok(match (args, input) {
        (0, 0) => None,
        (a, b) if b > a => Some(Issue::Input),
        _ => Some(Issue::Arguments),
    })
}

fn run(
    cmd: &mut Command,
    input: Option<&[u8]>,
    timeout: u64,
    stage: &str,
    program: Program,
    role: Role,
) -> Result<Vec<u8>> {
    let result = subprocess_as(cmd, input, timeout, 4 * 1024 * 1024, program, role)
        .with_context(|| stage.to_owned())?;
    ensure!(result.status.success(), "{stage} {}", result.status);
    Ok(result.stdout)
}

fn gh(args: &[&str]) -> Result<Value> {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "--hostname", "github.com"]).args(args);
    Ok(serde_json::from_slice(&run(
        &mut cmd,
        None,
        45,
        "GITHUB",
        Program::Gh,
        Role::Network,
    )?)?)
}

fn transfer(dir: &Path, args: &[&str]) -> Result<()> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
        ])
        .args(args);
    let role = match args.first().copied() {
        Some("clone") => Role::Clone,
        Some("fetch") => Role::Fetch,
        _ => Role::Write,
    };
    run(&mut cmd, None, 120, "GIT_TRANSFER", Program::Git, role)?;
    Ok(())
}

fn cargo(dir: &Path, args: &[&str]) -> Result<()> {
    cargo_output(dir, args).map(|_| ())
}

fn cargo_output(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(dir)
        .env(
            "CARGO_TARGET_DIR",
            dir.parent().context("WORKSPACE")?.join("build"),
        )
        .env("CARGO_NET_OFFLINE", "true")
        .args(args);
    let role = match args.first().copied() {
        Some("test") => Role::Test,
        Some("clippy" | "check") => Role::Verify,
        _ => Role::Execute,
    };
    run(&mut cmd, None, 600, "CARGO", Program::Cargo, role)
}

fn records(root: &Path) -> Result<PathBuf> {
    let standard = "target/swdf-worker";
    let ignored =
        crate::candidate_git::git_output(root, &["check-ignore", "--quiet", standard], None)?;
    match ignored.status.code() {
        Some(0) => Ok(root.join(standard)),
        Some(1) => {
            Ok(root.join(git(root, &["rev-parse", "--git-path", "swdf-worker"], None)?.trim()))
        }
        _ => anyhow::bail!("LOG_PATH"),
    }
}

fn revision(dir: &Path, name: &str) -> Result<String> {
    let hash = git(dir, &["rev-parse", "--verify", name], None)?;
    Ok(oid(&json!(hash.trim()))?.to_owned())
}

fn checkout(dir: &Path, commit: &str) -> Result<()> {
    git(dir, &["checkout", "--detach", commit], None)?;
    ensure!(revision(dir, "HEAD")? == commit, "HEAD_MISMATCH");
    Ok(())
}

fn clone_at(root: &Path, temp: &Path, base: &str) -> Result<PathBuf> {
    let dir = temp.join("project");
    transfer(
        temp,
        &[
            "clone",
            "--no-tags",
            "--no-hardlinks",
            "--no-checkout",
            "--",
            root.to_str().context("PATH")?,
            "project",
        ],
    )?;
    checkout(&dir, base)?;
    Ok(dir)
}

fn record(log: &mut File, stage: &str, data: &Value) -> Result<()> {
    let event = json!({"at":now()?,"stage":stage,"data":data});
    writeln!(log, "{event}")?;
    log.sync_all()?;
    eprintln!("{event}");
    Ok(())
}

fn verify_merge(
    dir: &Path,
    target: &Target,
    reference: &str,
    base: &str,
    head: &str,
    merge: &str,
) -> Result<bool> {
    transfer(dir, &["fetch", "--no-tags", &target.remote(), reference])?;
    let fetched = revision(dir, "FETCH_HEAD")?;
    if reference == format!("refs/heads/{}", target.branch) && fetched == base {
        return Ok(false);
    }
    ensure!(fetched == merge, "MERGE_MOVED");
    inspect_merge(dir, base, head, merge)?;
    Ok(true)
}

fn wait_for_ci(
    dir: &Path,
    target: &Target,
    pr: u64,
    branch: &str,
    base: &str,
    head: &str,
) -> Result<(String, u64, u64)> {
    let start = Instant::now();
    let timeout = Duration::from_secs(1800);
    let delay = Duration::from_secs(20);
    loop {
        watch::stage(Stage::Ci);
        ensure!(start.elapsed() < timeout, "CI_TIMEOUT");
        if let Some(check) = github::ready(target, pr, branch, base, head)? {
            ensure!(
                verify_merge(
                    dir,
                    target,
                    &format!("refs/pull/{pr}/merge"),
                    base,
                    head,
                    &check.0
                )?,
                "MERGE_MOVED"
            );
            if let Some(latest) = github::ready(target, pr, branch, base, head)? {
                ensure!(latest == check, "PR_CHANGED");
                return Ok(check);
            }
        }
        watch::wait(WaitFor::Ci, Instant::now() + delay, start + timeout);
        sleep(delay);
    }
}

trait Language {
    type Task: Change;
    fn name(&self) -> &'static str;
    fn target(&self) -> &Target;
    fn discover(&self, dir: &Path) -> Result<(Self::Task, Value)>;
}

trait Change {
    fn implement(&self, dir: &Path, candidate: &Value, before: &Value) -> Result<()>;
    fn verify(&self, dir: &Path, candidate: &Value, before: &Value) -> Result<(Value, Value)>;
    fn replay(&self, dir: &Path, candidate: &Value, before: &Value) -> Result<Value>;
    fn description(&self, candidate: &Value, before: &Value, measured: &Value) -> Result<String>;
}

impl Worker {
    pub fn maintain_self(approved: Option<&str>) -> Result<Value> {
        ensure!(approved.is_none(), "SELF_APPLY_REMOVED");
        watch::stage(Stage::Measure);
        let before = probes::measure(&env::current_exe()?)?;
        watch::stage(Stage::Select);
        let selected = select(&before)?;
        let choice = if selected.is_some() {
            Choice::Select
        } else {
            Choice::Idle
        };
        watch::self_measurement(choice, &before);
        watch::finish_cycle(choice.label());
        Ok(
            json!({"mode":"self","before":before,"selected":selected.map(Issue::key),
            "result":if selected.is_some(){"SELECT"}else{"IDLE"}}),
        )
    }

    pub fn run_profile(path: &Path, approved: Option<&str>) -> Result<Value> {
        config::route(None, path, approved)
    }

    fn develop(base: &str, bytes: &[u8], language: impl Language, execute: bool) -> Result<Value> {
        watch::profile(Some(1), Stage::Checkout);
        let profile = digest(&serde_json::from_slice(bytes)?);
        let target = language.target();
        let name = language.name();
        oid(&json!(base))?;
        let root = env::current_dir()?;
        ensure!(
            revision(&root, "HEAD")? == base
                && git(&root, &["status", "--porcelain"], None)?.is_empty()
                && (!execute
                    || git(&root, &["remote", "get-url", "origin"], None)?.trim()
                        == target.remote()),
            "CHECKOUT"
        );
        if execute {
            github::preflight(target, base)?;
        }
        let temp = tempfile::tempdir()?;
        let dir = clone_at(&root, temp.path(), base)?;
        watch::stage(Stage::Measure);
        let (task, mut before) = language.discover(&dir)?;
        watch::stage(Stage::Select);
        let scope = format!("{}/{}", target.id, target.branch);
        let at = now()?;
        let expires = at.checked_add(3600).context("TIME")?;
        let permit = json!({"type":"repository","version":1,"scope":scope,"base":base,"profile":profile,
            "authorizer":"checkout","issuedAt":at,"expiresAt":expires,"freshness":3600,
            "maxOrders":1,"reserve":1,"budget":1,"causeLimit":1,
            "profiles":{(name):{"hypothesis":"reproduced improvement with unchanged controls",
                "observation":{"kind":"replay","minimum":1}}}});
        let rows = before["candidates"].as_array().context("CANDIDATES")?;
        let ranked = product::ranked(rows)?;
        let eligible = ranked.len() as u64;
        let mut candidates = rows.clone();
        let selected = ranked.first().map(|c| c["id"].clone());
        let ranking = ranked
            .iter()
            .map(|c| json!({"issue":c["issue"],"avoidable":c["impact"]}))
            .collect();
        before["ranking"] = Value::Array(ranking);
        before["selected"] = json!(selected);
        let measurement = digest(&before);
        for c in &mut candidates {
            let id = &c["id"];
            let cause = digest(&json!([scope, base, id]));
            let order = json!({"v":1,"repo":target.id,"target":target.branch,"base":base,
                "workId":digest(&json!([cause,profile,measurement])),
                "problem":c["issue"],"goal":c["rationale"],"files":[c["file"]],
                "nonGoals":"Changes outside the selected source and regressions in other observations",
                "criteria":[{"id":"AC-1","given":measurement,"when":id,
                "then":"Resolve the selected finding and preserve controls"}]});
            ensure!(
                crate::call("parseOrder", &[order.to_string().into()])? == order,
                "ORDER"
            );
            c["source"] = c["profile"].take();
            c["profile"] = json!(name);
            c["cause"] = cause.into();
            c["version"] = 1.into();
            c["goal"] = order["goal"].clone();
            c["order"] = order;
        }
        let selection = json!({"base":base,"profile":profile,"until":at,"delegation":digest(&permit),
            "candidates":candidates,"selected":selected,"measurement":measurement});
        let summary = json!({"mode":"worker","language":name,"repo":target.repo,"profile":profile,"before":before,"base":base,
            "selection":selection});
        let result = product::dispatch(
            &selection,
            || {
                let choice = if selected.is_some() {
                    Choice::Select
                } else {
                    Choice::Idle
                };
                watch::measurement(choice, Some(eligible));
                if !execute || selected.is_none() {
                    return Ok(None);
                }
                watch::stage(Stage::Admit);
                let logs = records(&root)?;
                fs::create_dir_all(&logs)?;
                let db = Ledger::open(&logs.join("ledger.sqlite"))?;
                db.atomic(|| execution::ensure_observed(&db, &scope, now()?))?;
                let log = db.atomic(|| {
                    execution::ensure_observed(&db, &scope, now()?)?;
                    ensure!(
                        db.active(&scope)?.is_null()
                            && db.last("slot", &scope)?["key"].is_null()
                            && !db.individual_waiting(&scope)?,
                        "BUSY"
                    );
                    db.append("delegation", &scope, &permit)?;
                    db.append("intake", &scope, &selection)?;
                    File::create_new(logs.join(format!("{base}.jsonl"))).context("RUN_EXISTS")
                })?;
                Ok(Some((db, log)))
            },
            |candidate, reference, intake| {
                let mut report = summary.clone();
                report["selected"] = candidate["issue"].clone();
                report["selectionRef"] = reference.into();
                report["result"] = json!("SELECT");
                let Some((db, mut log)) = intake else {
                    return Ok(report);
                };
                record(&mut log, "SELECT", &report)?;
                let run = execution::Run {
                    dir: &dir,
                    target,
                    task: &task,
                    candidate,
                    before: &before,
                    log: &mut log,
                    db: &db,
                    permit: &permit,
                    base,
                    branch: format!("swdf/worker-{base}"),
                };
                match run.execute(&selection, report) {
                    Ok(value) => {
                        record(&mut log, "OBSERVED", &value)?;
                        Ok(value)
                    }
                    Err(error) => {
                        let key = crate::key_of(&candidate["order"]);
                        let job = db.load(&key)?;
                        let follow = db.last("follow", &key)?;
                        let stage = if !job["pending"].is_null() {
                            "RECONCILE"
                        } else if job["phase"] == "MERGED" {
                            follow["action"].as_str().unwrap_or("UNVERIFIED")
                        } else {
                            "HELD"
                        };
                        let reason = error.to_string();
                        match stage {
                            "RECONCILE" => watch::stop(Mark::Unknown, Some(&reason)),
                            "HELD" => watch::stop(Mark::Held, Some(&reason)),
                            _ => {}
                        }
                        watch::finish_cycle(stage);
                        record(
                            &mut log,
                            stage,
                            &json!({"reason":reason,"key":key,
                        "phase":job["phase"],"pending":job["pending"],"merge":job["merge"]}),
                        )?;
                        Err(error)
                    }
                }
            },
        )?;
        if let Some(decision) = result["result"].as_str() {
            watch::finish_cycle(decision);
        }
        if result["result"] == "IDLE" {
            let mut report = summary;
            report["result"] = json!("IDLE");
            report["selectionRef"] = result["selectionRef"].clone();
            return Ok(report);
        }
        Ok(result)
    }
}

#[test]
fn only_a_reproduced_issue_can_be_selected_and_other_measurements_must_hold() -> Result<()> {
    let sample = |a: u64, b: u64| json!({"arguments":a,"input":b,"controls":5});
    assert_eq!(select(&sample(0, 0))?, None);
    assert_eq!(select(&sample(1, 2))?, Some(Issue::Input));
    assert_eq!(select(&sample(1, 1))?, Some(Issue::Arguments));
    assert!(select(&json!({"controls":5})).is_err());
    assert!(select(&json!({"controls":4,"arguments":2,"input":0})).is_err());
    assert!(select(&sample(10, 6)).is_err());
    Ok(())
}
