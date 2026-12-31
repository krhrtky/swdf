use super::{
    Worker, clone_at, git, oid,
    repair::{self, Edit},
    revision, string, subprocess_as,
};
use crate::{
    digest,
    watch::{self, Choice, Mark, Program, Role, Stage},
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

mod scope;

const TASK: &str = "candidate-type-v1";
const SOURCE: &str = "src/candidate.rs";
const TEST: &str = "tests/candidate.rs";
const FILES: [&str; 2] = [SOURCE, TEST];
const LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    id: String,
    files: Vec<String>,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    ensure!(path.symlink_metadata()?.is_file(), "PLAN_FILE");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT, "PLAN_SIZE");
    Ok(bytes)
}

fn load_plan(path: &Path) -> Result<String> {
    let text = String::from_utf8(read(path)?)?;
    let mut blocks = text.split("```swdf-plan\n");
    let title = blocks.next().context("PLAN")?;
    let (header, _) = blocks
        .next()
        .and_then(|s| s.split_once("\n```"))
        .context("PLAN")?;
    ensure!(
        title.starts_with("# ") && blocks.next().is_none() && header.starts_with('{'),
        "PLAN"
    );
    let plan: Plan = serde_json::from_str(header)?;
    ensure!(plan.id == TASK && plan.files == FILES, "PLAN_SCOPE");
    Ok(text)
}

fn check_base(root: &Path, base: &str) -> Result<()> {
    oid(&json!(base))?;
    ensure!(
        revision(root, "HEAD")? == base
            && git(root, &["status", "--porcelain", "--", SOURCE, TEST], None)?.is_empty(),
        "CHECKOUT"
    );
    for file in FILES {
        let path = root.join(file);
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file()
                && meta.nlink() == 1
                && path.canonicalize()? == path
                && git(root, &["ls-tree", base, "--", file], None)?.starts_with("100644 blob ")
                && fs::read_to_string(&path)?
                    == git(root, &["show", &format!("{base}:{file}")], None)?,
            "SOURCE_CHANGED"
        );
    }
    Ok(())
}

fn prompt(plan: &str, source: &str, tests: &str) -> String {
    format!(
        r#"Implement the Rust refactoring described in the plan. No tools, file operations or commands.
Return JSON edits against the ORIGINAL files. Each old must match exactly once, no overlap.
In {SOURCE} only edit from struct Module up to fn input (exclusive), the boolean comparison
in validate_profile and the two assignments to required_types[file] and actual_types[file].
Use private enum ExprType {{ Boolean, Number }}, result_type: ExprType, Result<ExprType> in type_of
and Result<(&'a str, ExprType, usize)> in expression. Use m.result_type == ExprType::Boolean,
m.result_type.as_str().into() and actual_type.as_str().into() for the two assignments.
Spell out ExprType::Boolean and ExprType::Number in type_of. Keep kind == self.result_type.
In {TEST} only insert assertions inside existing test functions. Use whole lines including
the final newline and retain old verbatim at the start or end of new. Cover returnType and
static/type expected and actual using assert_eq!. Do not add, remove or skip tests.
Use rustfmt for Rust 2024, including a trailing comma on the last enum variant.
Plan:
{plan}
{SOURCE}:
{source}
{TEST}:
{tests}"#
    )
}

fn patch(dir: &Path, base: &str) -> Result<String> {
    ensure!(
        git(dir, &["diff", "--name-status", base], None)? == format!("M\t{SOURCE}\nM\t{TEST}\n")
            && git(dir, &["diff", "--summary", base], None)?.is_empty()
            && git(dir, &["ls-files", "--others", "--exclude-standard"], None)?.is_empty(),
        "SCOPE"
    );
    let diff = git(
        dir,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--full-index",
            base,
        ],
        None,
    )?;
    ensure!(diff.len() <= LIMIT, "PATCH_SIZE");
    Ok(diff)
}

fn artifacts(root: &Path, review: &str, create: bool) -> Result<PathBuf> {
    ensure!(
        review.len() == 64
            && review
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "REVIEW"
    );
    let mut path = root.to_owned();
    for name in ["target", "swdf-plan", review] {
        path.push(name);
        if create && !path.exists() {
            fs::create_dir(&path)?;
        }
        ensure!(
            path.symlink_metadata()?.is_dir() && path.canonicalize()? == path,
            "PLAN_OUTPUT"
        );
    }
    Ok(path)
}

fn save(dir: &Path, file: &str, bytes: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.persist(dir.join(file))?;
    Ok(())
}

fn check(dir: &Path, label: &str, args: &[&str]) -> Result<String> {
    eprintln!("swdf worker {label}");
    let mut cmd = Command::new(args[0]);
    cmd.args(&args[1..])
        .current_dir(dir)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TARGET_DIR", dir.join("target"));
    let (program, role) = if args[0] == "cargo" {
        (Program::Cargo, Role::Test)
    } else {
        (Program::Target, Role::Verify)
    };
    let output = subprocess_as(&mut cmd, None, 1800, 16 * 1024 * 1024, program, role)
        .with_context(|| label.to_owned())?;
    if !output.status.success() {
        for bytes in [&output.stdout, &output.stderr] {
            eprintln!(
                "{}",
                String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(4096)..])
            );
        }
        bail!("{label} {}", output.status);
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn verify(dir: &Path, original: &str, tests: &str, extended: &str, changed: &str) -> Result<()> {
    let suite = [
        "cargo",
        "test",
        "--locked",
        "--offline",
        "--all-features",
        "--test",
        "candidate",
    ];
    let count = tests.lines().filter(|line| *line == "#[test]").count();
    ensure!(count > 0, "EMPTY_TEST_SUITE");
    fs::write(dir.join(SOURCE), original)?;
    for (label, content) in [("BASELINE", tests), ("COMPATIBILITY", extended)] {
        fs::write(dir.join(TEST), content)?;
        let output = check(dir, label, &suite)?;
        ensure!(
            output.contains(&format!(
                "test result: ok. {count} passed; 0 failed; 0 ignored;"
            )) && fs::read_to_string(dir.join(SOURCE))? == original
                && fs::read_to_string(dir.join(TEST))? == content,
            "{label}_INCOMPLETE"
        );
    }
    fs::write(dir.join(SOURCE), changed)?;
    let output = check(dir, "VERIFY", &["./verify.sh"])?;
    ensure!(
        output.contains("runtime tests passed, A01-A66 represented locally"),
        "VERIFY_INCOMPLETE"
    );
    Ok(())
}

fn review_id(base: &str, plan: &str, diff: &str) -> String {
    digest(&json!([base, plan, diff]))
}

impl Worker {
    pub fn run_plan(path: &Path, args: &[&str]) -> Result<Value> {
        watch::stage(Stage::Checkout);
        let root = env::current_dir()?.canonicalize()?;
        let document = load_plan(path)?;
        let base = revision(&root, "HEAD")?;
        let plan = digest(&json!(document));
        let mut result = json!({"mode":"plan","task":TASK,"files":FILES,"plan":plan,"base":base,"result":"SELECT"});
        let (prepared, review, write) = match args {
            [] => (None, None, false),
            ["--base", sha, rest @ ..] => {
                ensure!(*sha == base, "CHECKOUT");
                match rest {
                    [] => (None, None, false),
                    ["--edits", file] => (Some(Path::new(file)), None, false),
                    ["--verify", id] => (None, Some(*id), false),
                    ["--verify", id, "--write"] => (None, Some(*id), true),
                    _ => bail!("PLAN_ARGUMENTS"),
                }
            }
            _ => bail!("PLAN_ARGUMENTS"),
        };
        check_base(&root, &base)?;
        watch::stage(Stage::Select);
        if review.is_none()
            && prepared.is_none()
            && scope::completed(
                &fs::read_to_string(root.join(SOURCE))?,
                &fs::read_to_string(root.join(TEST))?,
            )
        {
            result["result"] = json!("IDLE");
            watch::measurement(Choice::Idle, Some(0));
            watch::finish_cycle("IDLE");
            return Ok(result);
        }
        watch::measurement(Choice::Select, Some(1));
        if args.is_empty() {
            watch::finish_cycle("SELECT");
            return Ok(result);
        }
        watch::stage(Stage::Checkout);
        let temp = tempfile::tempdir()?;
        let dir = clone_at(&root, temp.path(), &base)?;
        watch::stage(Stage::Build);
        let source = fs::read_to_string(dir.join(SOURCE))?;
        let tests = fs::read_to_string(dir.join(TEST))?;
        let input = match review {
            Some(id) => Some(read(&artifacts(&root, id, false)?.join("edits.json"))?),
            None => prepared.map(read).transpose()?,
        };
        let proposal = repair::propose(&prompt(&document, &source, &tests), input)?;
        let edits = &proposal.edits;
        ensure!(
            (1..=64).contains(&edits.len())
                && edits.iter().all(|e| FILES.contains(&e.file.as_str())),
            "SCOPE"
        );
        let changed = scope::render(SOURCE, &source, edits)?;
        let extended = scope::render(TEST, &tests, edits)?;
        fs::write(dir.join(SOURCE), &changed)?;
        fs::write(dir.join(TEST), &extended)?;
        let diff = patch(&dir, &base)?;
        let id = review_id(&base, &plan, &diff);
        ensure!(
            review.is_none_or(|approved| approved == id),
            "REVIEW_CHANGED"
        );
        let output = artifacts(&root, &id, review.is_none())?;
        let path_to_patch = output.join("candidate.patch");
        result["review"] = json!(id);
        result["patch"] = json!(path_to_patch);
        check_base(&root, &base)?;
        ensure!(load_plan(path)? == document, "PLAN_CHANGED");
        if review.is_some() {
            watch::stage(Stage::Verify);
            ensure!(read(&path_to_patch)? == diff.as_bytes(), "REVIEW_CHANGED");
            verify(&dir, &source, &tests, &extended, &changed)?;
            ensure!(
                revision(&dir, "HEAD")? == base && patch(&dir, &base)? == diff,
                "CANDIDATE_CHANGED"
            );
            check_base(&root, &base)?;
            ensure!(
                load_plan(path)? == document && read(&path_to_patch)? == diff.as_bytes(),
                "REVIEW_CHANGED"
            );
            result["checks"] = json!(["BASELINE", "COMPATIBILITY", "VERIFY"]);
            result["result"] = json!("REVIEW_READY");
            watch::mark(Mark::Verified, None);
            if write {
                watch::stage(Stage::Apply);
                git(&root, &["apply", "--check", "-"], Some(diff.as_bytes()))?;
                git(&root, &["apply", "-"], Some(diff.as_bytes()))?;
                result["result"] = json!("WRITTEN");
                watch::mark(Mark::Applied, None);
            }
        } else {
            save(&output, "edits.json", &serde_json::to_vec(&proposal)?)?;
            save(&output, "candidate.patch", diff.as_bytes())?;
            result["result"] = json!("PROPOSED");
        }
        save(&output, "report.json", &serde_json::to_vec_pretty(&result)?)?;
        watch::finish_cycle(string(&result["result"])?);
        Ok(result)
    }
}
