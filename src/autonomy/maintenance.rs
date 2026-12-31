use super::Worker;
use crate::{
    candidate_git::git,
    github::{inspect_merge, now, oid},
    runner::subprocess,
};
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

const SOURCE: &str = "src/main.rs";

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

    fn title(self) -> &'static str {
        match self {
            Self::Arguments => "不正な UTF-8 の引数で CLI がパニックになるのを防ぐ",
            Self::Input => "不正な UTF-8 の入力にもコマンド固有のエラーを返す",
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

fn fixed(issue: Issue, before: &Value, after: &Value) -> Result<()> {
    let mut expected = before.clone();
    expected[issue.key()] = 0.into();
    ensure!(
        select(before)? == Some(issue) && after == &expected,
        "REGRESSION"
    );
    Ok(())
}

fn run(cmd: &mut Command, input: Option<&[u8]>, timeout: u64, stage: &str) -> Result<Vec<u8>> {
    let result =
        subprocess(cmd, input, timeout, 4 * 1024 * 1024).with_context(|| stage.to_owned())?;
    ensure!(result.status.success(), "{stage} {}", result.status);
    Ok(result.stdout)
}

fn gh(args: &[&str]) -> Result<Value> {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "--hostname", "github.com"]).args(args);
    Ok(serde_json::from_slice(&run(&mut cmd, None, 45, "GITHUB")?)?)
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
    run(&mut cmd, None, 120, "GIT_TRANSFER")?;
    Ok(())
}

fn cargo(dir: &Path, args: &[&str]) -> Result<()> {
    cargo_output(dir, args).map(|_| ())
}

fn cargo_output(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let mut cmd = Command::new("cargo");
    cmd.current_dir(dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env("CARGO_NET_OFFLINE", "true")
        .args(args);
    run(&mut cmd, None, 600, "CARGO")
}

fn build(dir: &Path) -> Result<Value> {
    cargo(dir, &["build", "--locked", "--bin", "swdf"])?;
    probes::measure(&dir.join("target/debug/swdf"))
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
    loop {
        ensure!(start.elapsed() < Duration::from_secs(1800), "CI_TIMEOUT");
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
        sleep(Duration::from_secs(20));
    }
}

enum Work {
    Cli(Issue),
    Repository(repository::Survey),
}

impl Work {
    fn name(&self) -> String {
        match self {
            Self::Cli(issue) => issue.key().to_owned(),
            Self::Repository(survey) => survey.name(),
        }
    }

    fn replay(&self, dir: &Path, config: &RustProfile, before: &Value) -> Result<Value> {
        match self {
            Self::Cli(_) => build(dir),
            Self::Repository(survey) => survey.replay(dir, config, before),
        }
    }

    fn measure(&self, dir: &Path, config: &RustProfile, before: &Value) -> Result<(Value, Value)> {
        match self {
            Self::Cli(issue) => {
                let measured = build(dir)?;
                fixed(*issue, before, &measured)?;
                let next = json!(select(&measured)?.map(Issue::key));
                Ok((measured, next))
            }
            Self::Repository(survey) => survey.measure(dir, config, before),
        }
    }
}

impl Worker {
    pub fn maintain_self(approved: Option<&str>) -> Result<Value> {
        let Some(base) = approved else {
            let before = probes::measure(&env::current_exe()?)?;
            let selected = select(&before)?;
            return Ok(
                json!({"mode":"self","before":before,"selected":selected.map(Issue::key),
                "result":if selected.is_some() {"SELECT"} else {"IDLE"}}),
            );
        };
        let bytes = include_bytes!("../../examples/rust/swdf.json");
        Self::maintain(base, bytes, RustProfile::parse(bytes)?, true, true)
    }

    pub fn run_profile(path: &Path, approved: Option<&str>) -> Result<Value> {
        config::route(None, path, approved)
    }

    fn maintain(
        base: &str,
        bytes: &[u8],
        config: RustProfile,
        legacy: bool,
        execute: bool,
    ) -> Result<Value> {
        let profile = crate::digest(&serde_json::from_slice(bytes)?);
        let target = &config.github;
        let mode = if legacy { "self" } else { "worker" };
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
        let (work, before) = if legacy {
            let cli = build(&dir)?;
            (select(&cli)?.map(Work::Cli), cli)
        } else {
            let (survey, before) = repository::Survey::discover(&dir, &config)?;
            (survey.map(Work::Repository), before)
        };
        let selection = if legacy {
            let candidates = work.iter().map(|w| {
                let id = w.name();
                json!({"id":id,"issue":id,"priority":1,"impact":before[&id],"firstSeen":0,"reason":"PROPOSE"})
            }).collect::<Vec<_>>();
            json!({"base":base,"profile":profile,"candidates":candidates,"selected":work.as_ref().map(Work::name)})
        } else {
            json!({"base":base,"profile":profile,"candidates":before["candidates"],"selected":before["selected"],"measurement":crate::digest(&before)})
        };
        let mut report =
            json!({"mode":mode,"repo":target.repo,"profile":profile,"before":before,"base":base});
        let result = product::dispatch(
            &selection,
            || {
                if !execute || work.is_none() {
                    return Ok(None);
                }
                let logs = PathBuf::from(format!("target/swdf-{mode}"));
                fs::create_dir_all(&logs)?;
                let db = crate::ledger::Ledger::open(&logs.join("ledger.sqlite"))?;
                let scope = format!("{}/{}", target.id, target.branch);
                let log = db.atomic(|| {
                    execution::ensure_observed(&db, &scope, now()?)?;
                    ensure!(db.active(&scope)?.is_null(), "BUSY");
                    db.append("intake", &scope, &selection)?;
                    File::create_new(logs.join(format!("{base}.jsonl"))).context("RUN_EXISTS")
                })?;
                Ok(Some((db, log)))
            },
            |candidate, reference, intake| {
                let work = work.as_ref().context("SELECTION")?;
                ensure!(candidate["issue"] == work.name(), "SELECTION");
                report["selected"] = json!(work.name());
                report["selectionRef"] = json!(reference);
                report["result"] = json!("SELECT");
                let Some((db, mut log)) = intake else {
                    return Ok(report.clone());
                };
                record(&mut log, "SELECT", &report)?;
                let run = execution::Run {
                    dir: &dir,
                    config: &config,
                    work,
                    before: &before,
                    log: &mut log,
                    db: &db,
                    base,
                    branch: format!("swdf/{mode}-{base}"),
                };
                match run.execute(&selection, report.clone()) {
                    Ok(value) => {
                        record(&mut log, "OBSERVED", &value)?;
                        Ok(value)
                    }
                    Err(error) => {
                        let key = format!("{}/{reference}", target.id);
                        let job = db.load(&key)?;
                        let follow = db.last("follow", &key)?;
                        let stage = if !job["pending"].is_null() {
                            "RECONCILE"
                        } else if job["phase"] == "MERGED" {
                            follow["action"].as_str().unwrap_or("UNVERIFIED")
                        } else {
                            "HELD"
                        };
                        record(
                            &mut log,
                            stage,
                            &json!({"reason":error.to_string(),"key":key,
                            "phase":job["phase"],"pending":job["pending"],"merge":job["merge"]}),
                        )?;
                        Err(error)
                    }
                }
            },
        )?;
        if result["result"] == "IDLE" {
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
    fixed(Issue::Arguments, &sample(9, 6), &sample(0, 6))?;
    assert!(fixed(Issue::Arguments, &sample(9, 5), &sample(0, 6)).is_err());
    assert!(fixed(Issue::Arguments, &sample(9, 6), &sample(1, 6)).is_err());
    Ok(())
}
