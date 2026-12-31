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

    fn measure(&self, dir: &Path, config: &RustProfile, before: &Value) -> Result<Value> {
        match self {
            Self::Cli(issue) => {
                let measured = build(dir)?;
                fixed(*issue, before, &measured)?;
                Ok(measured)
            }
            Self::Repository(survey) => survey.measure(dir, config, before),
        }
    }
}

fn apply(
    dir: &Path,
    base: &str,
    config: &RustProfile,
    work: &Work,
    before: &Value,
    log: &mut File,
) -> Result<Value> {
    let target = &config.github;
    let (file, title) = match work {
        Work::Cli(issue) => (SOURCE, issue.title().to_owned()),
        Work::Repository(survey) => (survey.file(), survey.title()),
    };
    cargo(dir, &["fmt", "--package", &config.package, "--", "--check"])?;
    let source = dir.join(file);
    let original = fs::read_to_string(&source)?;
    let candidate = match work {
        Work::Cli(issue) => repair::implement(&original, *issue)?,
        Work::Repository(survey) => survey.implement(&original)?,
    };
    fs::write(&source, candidate)?;
    cargo(dir, &["fmt", "--package", &config.package])?;
    ensure!(
        git(dir, &["diff", "--name-only", base], None)? == format!("{file}\n"),
        "SCOPE"
    );
    git(dir, &["add", "--", file], None)?;
    ensure!(
        git(dir, &["diff", "--cached", "--name-status", base], None)? == format!("M\t{file}\n")
            && git(dir, &["diff", "--cached", "--summary", base], None)?.is_empty(),
        "SCOPE"
    );
    git(dir, &["commit", "-m", &title], None)?;
    let head = revision(dir, "HEAD")?;
    let tree = revision(dir, "HEAD^{tree}")?;
    ensure!(
        git(dir, &["show", "-s", "--format=%P", &head], None)?.trim() == base,
        "PARENT"
    );
    record(
        log,
        "IMPLEMENTED",
        &json!({"head":head,"tree":tree,"file":file}),
    )?;
    let measured = work.measure(dir, config, before)?;
    cargo(
        dir,
        &[
            "clippy",
            "--locked",
            "-p",
            &config.package,
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    )?;
    cargo(
        dir,
        &[
            "test",
            "--locked",
            "-p",
            &config.package,
            "--",
            "--test-threads=4",
        ],
    )?;
    ensure!(
        git(dir, &["status", "--porcelain"], None)?.is_empty(),
        "DIRTY_CANDIDATE"
    );
    record(log, "VERIFIED", &measured)?;

    let mode = match work {
        Work::Cli(_) => "self",
        Work::Repository(_) => "worker",
    };
    let branch = format!("swdf/{mode}-{base}");
    let reference = format!("refs/heads/{branch}");
    github::preflight(target, base)?;
    record(log, "PUSH", &json!({"branch":branch,"head":head}))?;
    transfer(
        dir,
        &[
            "push",
            &format!("--force-with-lease={reference}:"),
            &target.remote(),
            &format!("{head}:{reference}"),
        ],
    )?;
    let description = match work {
        Work::Cli(issue) => format!(
            "SWDF の自己保守ワーカーが CLI の不正な UTF-8 入力を計測し、失敗件数が最も多い `{}` を選定しました。\n\n| 条件 | 修正前の失敗 | 候補の失敗 |\n|---|---:|---:|\n| 引数（9例） | {} | {} |\n| 標準入力（6例） | {} | {} |",
            issue.key(),
            before["arguments"],
            measured["arguments"],
            before["input"],
            measured["input"]
        ),
        Work::Repository(survey) => survey.description(before, &measured),
    };
    let body = format!(
        "{description}\n\n変更対象は `{file}` のみです。\n\n基点 `{base}`\n\n候補 `{head}`\n\nPR と push の CI に合格し、仮マージを照合した後にマージし、反映されたコミットを再計測します。"
    );
    record(log, "OPEN_PR", &json!({"branch":branch}))?;
    let pr = github::open(target, &branch, &head, &title, &body)?;
    record(log, "PR_CREATED", &json!({"pr":pr,"head":head}))?;
    let (preview, ci, job) = wait_for_ci(dir, target, pr, &branch, base, &head)?;
    record(
        log,
        "CI_PASSED",
        &json!({"pr":pr,"preview":preview,"head":head,"run":ci,"job":job}),
    )?;
    record(
        log,
        "MERGE",
        &json!({"pr":pr,"preview":preview,"head":head}),
    )?;
    let merge = github::merge(target, pr, &head)?;
    record(log, "MERGE_RESPONSE", &json!({"pr":pr,"merge":merge}))?;
    let sent = Instant::now();
    while !github::confirmed(target, pr, base, &head, &merge)?
        || !verify_merge(
            dir,
            target,
            &format!("refs/heads/{}", target.branch),
            base,
            &head,
            &merge,
        )?
    {
        ensure!(
            sent.elapsed() < Duration::from_secs(60),
            "MERGE_UNCONFIRMED"
        );
        sleep(Duration::from_secs(3));
    }
    record(log, "MERGED", &json!({"merge":merge,"tree":tree}))?;
    checkout(dir, &merge)?;
    cargo(dir, &["clean", "-p", &config.package])?;
    let after = work.measure(dir, config, before)?;
    record(log, "MEASURED", &after)?;
    ensure!(after == measured, "POST_MERGE_REGRESSION");
    let next = match work {
        Work::Cli(_) => json!(select(&after)?.map(Issue::key)),
        Work::Repository(_) => after["next"].clone(),
    };
    Ok(
        json!({"mode":mode,"repo":target.repo,"result":"OBSERVED","selected":work.name(),"base":base,
        "head":head,"tree":tree,"pr":pr,"ci":ci,"merge":merge,"before":before,"after":after,
        "next":next}),
    )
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
        Self::maintain(
            base,
            include_bytes!("../../examples/rust/swdf.json"),
            true,
            true,
        )
    }

    pub fn run_profile(path: &Path, approved: Option<&str>) -> Result<Value> {
        let head = revision(&env::current_dir()?, "HEAD")?;
        Self::maintain(
            approved.unwrap_or(&head),
            &fs::read(path)?,
            false,
            approved.is_some(),
        )
    }

    fn maintain(base: &str, bytes: &[u8], legacy: bool, execute: bool) -> Result<Value> {
        let config = RustProfile::parse(bytes)?;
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
        let Some(work) = work else {
            return Ok(
                json!({"mode":mode,"repo":target.repo,"profile":profile,"result":"IDLE","before":before,"base":base}),
            );
        };
        let selection = json!({"mode":mode,"repo":target.repo,"profile":profile,"result":"SELECT","selected":work.name(),"before":before,"base":base});
        if !execute {
            return Ok(selection);
        }
        let logs = PathBuf::from(format!("target/swdf-{mode}"));
        fs::create_dir_all(&logs)?;
        let mut log = File::create_new(logs.join(format!("{base}.jsonl"))).context("RUN_EXISTS")?;
        record(&mut log, "SELECT", &selection)?;
        match apply(&dir, base, &config, &work, &before, &mut log) {
            Ok(report) => {
                record(&mut log, "OBSERVED", &report)?;
                Ok(report)
            }
            Err(error) => {
                record(&mut log, "HELD", &json!({"reason":error.to_string()}))?;
                Err(error)
            }
        }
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
