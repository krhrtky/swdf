#![cfg(unix)]

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::symlink, process::Command};

#[path = "runtime/watch.rs"]
mod watch;

#[cfg(not(feature = "typescript"))]
#[test]
fn default_worker_exposes_only_rust_and_rejects_typescript_before_starting() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", dir.path())
            .args(args)
            .output()
    };
    let output = run(&["worker", "--capabilities"])?;
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout)?,
        json!({"default":"rust","languages":["rust"]})
    );
    let local = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/examples/typescript/local.json"
    );
    for args in [
        ["worker", "--profile", local].as_slice(),
        &["worker", "--local"],
        &["demo"],
        &["execute"],
        &["static-check"],
    ] {
        let output = run(args)?;
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr)?.trim(),
            "TYPESCRIPT_DISABLED",
            "{args:?}"
        );
    }
    assert!(fs::read_dir(dir.path())?.next().is_none());
    Ok(())
}

#[cfg(feature = "typescript")]
#[test]
fn standalone_binary_needs_only_git_for_both_local_workflows() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let git = env::split_paths(&env::var_os("PATH").context("PATH")?)
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .context("git")?;
    let program = temp.path().join("swdf");
    // With fs::copy a concurrent fork can inherit the writer and cause ETXTBSY on Linux.
    assert!(
        Command::new("cp")
            .arg(env!("CARGO_BIN_EXE_swdf"))
            .arg(&program)
            .status()?
            .success()
    );
    symlink(git.canonicalize()?, temp.path().join("git"))?;
    for multi in [false, true] {
        let mut cmd = Command::new(&program);
        cmd.current_dir(temp.path())
            .env_clear()
            .env("PATH", temp.path())
            .arg("demo");
        if multi {
            cmd.arg("--multi");
        }
        let output = cmd.output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(result["phase"], "MERGED");
        assert_eq!(result["attempt"], 2);
        let writes: Vec<_> = result["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s.as_str()?.strip_prefix("ISSUE/"))
            .collect();
        assert_eq!(writes, ["createRef", "createPR", "publishStatus", "merge"]);
        let mutations = result["mutations"].as_array().unwrap();
        assert_eq!(mutations.len(), if multi { 3 } else { 2 });
        assert!(mutations.iter().all(|row| row[1] == "KILLED"));
        let cases: u64 = result["reports"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row[0] != "static" && row[0] != "control")
            .map(|row| row[1].as_u64().unwrap())
            .sum();
        assert_eq!(json!(cases), if multi { 221 } else { 215 });
    }
    Ok(())
}

#[test]
fn inspect_merge_checks_the_candidate_parent_and_the_ordered_merge_tree() -> Result<()> {
    use swdf::candidate_git::{git, init_fixture};

    let temp = tempfile::tempdir()?;
    let repo = temp.path();
    let run = |args: &[&str]| -> Result<String> { Ok(git(repo, args, None)?.trim().into()) };
    let base = init_fixture(repo, &json!({"file": "before"}))?;
    let old_tree = run(&["write-tree"])?;
    fs::write(repo.join("file"), "after")?;
    run(&["add", "file"])?;
    let tree = run(&["write-tree"])?;
    let head = run(&["commit-tree", &tree, "-p", &base, "-m", "change"])?;
    let preview =
        |t: &str, a: &str, b: &str| run(&["commit-tree", t, "-p", a, "-p", b, "-m", "merge"]);
    let merge = preview(&tree, &base, &head)?;
    let inspect = |b: &str, m: &str| {
        Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(repo)
            .args(["inspect-merge", b, &head, m])
            .output()
    };
    let output = inspect(&base, &merge)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout)?,
        json!({"base":base, "head":head, "merge":merge, "tree":tree})
    );
    let other = run(&["commit-tree", &old_tree, "-m", "other base"])?;
    for (b, m, reason) in [
        ("HEAD", merge.clone(), "SHA"),
        (&other, merge, "TEST_MERGE"),
        (&other, preview(&tree, &other, &head)?, "PARENT"),
        (&base, preview(&tree, &head, &base)?, "TEST_MERGE"),
        (&base, preview(&old_tree, &base, &head)?, "TEST_MERGE"),
    ] {
        let output = inspect(b, &m)?;
        assert!(!output.status.success());
        assert_eq!(String::from_utf8(output.stderr)?.trim(), reason);
    }
    assert_eq!(run(&["rev-parse", "HEAD"])?, base);
    Ok(())
}

#[test]
fn self_worker_selects_the_most_frequent_cli_failure_without_writing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .current_dir(temp.path())
        .env_clear()
        .args(["worker", "--self"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["mode"], "self");
    let before = &report["before"];
    assert_eq!(before["controls"], 5);
    let arguments = before["arguments"].as_u64().context("arguments")?;
    let input = before["input"].as_u64().context("input")?;
    assert!(arguments <= 9 && input <= 6);
    let (result, selected) = match (arguments, input) {
        (0, 0) => ("IDLE", Value::Null),
        (a, i) if a >= i => ("SELECT", json!("arguments")),
        _ => ("SELECT", json!("input")),
    };
    assert_eq!(report["result"], result);
    assert_eq!(report.get("selected"), Some(&selected));
    let apply = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .current_dir(temp.path())
        .env_clear()
        .env("PATH", temp.path())
        .args(["worker", "--self", "--apply", &"a".repeat(40)])
        .output()?;
    assert_eq!(apply.status.code(), Some(1));
    assert!(apply.stdout.is_empty());
    assert_eq!(
        String::from_utf8(apply.stderr)?.trim(),
        "SELF_APPLY_REMOVED"
    );
    assert!(fs::read_dir(temp.path())?.next().is_none());
    Ok(())
}

#[test]
fn ordinary_worker_explores_an_unrelated_rust_package_without_remote_access() -> Result<()> {
    use swdf::candidate_git::{git, init_fixture};

    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("labels");
    let base = init_fixture(
        &repo,
        &json!({
            "Cargo.toml":"[package]\nname = \"labels\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            "Cargo.lock":"version = 3\n\n[[package]]\nname = \"labels\"\nversion = \"0.1.0\"\n",
            "src/main.rs":"fn label() -> &'static str { \"ok\" }\nfn main() { println!(\"{}\", label()); }\n"
        }),
    )?;
    let file = dir.path().join("profile.json");
    let config = json!({
        "package":"labels", "binary":"labels", "files":["src/main.rs"],
        "workloads":[{"args":[],"fields":[]}],
        "github":{"repo":"example/labels","id":123,"branch":"trunk","workflow":42,
        "path":".github/workflows/ci.yml","job":"Cargo"}
    });
    fs::write(&file, config.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .current_dir(&repo)
        .args(["worker", "--profile"])
        .arg(&file)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["base"], base);
    assert_eq!(report["repo"], config["github"]["repo"]);
    assert_eq!(report["result"], "SELECT");
    assert_eq!(
        report["selected"],
        "src/main.rs:1 clippy::missing_const_for_fn"
    );
    let before = &report["before"];
    let selected = before["candidates"]
        .as_array()
        .context("candidates")?
        .iter()
        .find(|c| c["id"] == before["selected"])
        .context("selected")?;
    assert_eq!(selected["reason"], "PROPOSE");
    assert_eq!(selected["issue"], report["selected"]);
    assert_eq!(selected["issue"], before["ranking"][0]["issue"]);
    assert_eq!(selected["impact"], before["ranking"][0]["avoidable"]);
    let selection = &report["selection"];
    assert_eq!(report["language"], "rust");
    assert_eq!(selection["base"], base);
    assert_eq!(selection["measurement"], swdf::digest(before));
    assert_eq!(selection["selected"], selected["id"]);
    assert_eq!(selection["profile"], swdf::digest(&config));
    assert_eq!(report["selectionRef"], swdf::digest(selection));
    assert_eq!(before["profile"]["controls"].as_array().unwrap().len(), 1);
    assert!(!repo.join("target").exists());
    assert!(git(&repo, &["status", "--porcelain"], None)?.is_empty());
    Ok(())
}

#[test]
fn rust_worker_prioritizes_a_failed_acceptance_goal_over_clippy() -> Result<()> {
    use swdf::candidate_git::{git, init_fixture};

    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("inventory");
    let source = r#"fn available(stock: u32, requested: u32) -> bool { stock > requested }
fn main() {
    let mut stock = String::new();
    std::io::stdin().read_line(&mut stock).unwrap();
    let requested = std::env::args().nth(1).unwrap().parse().unwrap();
    let ok = available(stock.trim().parse().unwrap(), requested);
    println!("{{\"available\":{ok}}}");
}
"#;
    let base = init_fixture(
        &repo,
        &json!({
            "Cargo.toml":"[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            "Cargo.lock":"version = 3\n\n[[package]]\nname = \"inventory\"\nversion = \"0.1.0\"\n",
            "src/main.rs":source
        }),
    )?;
    let config = json!({
        "kind":"rust","package":"inventory","binary":"inventory","files":["src/main.rs"],
        "workloads":[{"args":["2"],"stdin":"4\n","fields":["/available"]}],
        "goals":[
            {"id":"partial","file":"src/main.rs","title":"Allow a partial order",
             "args":["2"],"stdin":"4\n","pointer":"/available","expected":true},
            {"id":"exact","file":"src/main.rs","title":"Allow ordering all remaining stock",
             "args":["4"],"stdin":"4\n","pointer":"/available","expected":true}
        ],
        "github":{"repo":"example/inventory","id":123,"branch":"trunk","workflow":42,
                  "path":".github/workflows/ci.yml","job":"Cargo"}
    });
    let file = dir.path().join("profile.json");
    fs::write(&file, config.to_string())?;
    let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .current_dir(&repo)
        .args(["worker", "--profile"])
        .arg(&file)
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let before = &report["before"];
    assert_eq!(
        before["goals"],
        json!([
            {"id":"partial","actual":true,"expected":true,"met":true},
            {"id":"exact","actual":false,"expected":true,"met":false}
        ])
    );
    let selection = &report["selection"];
    let rows = selection["candidates"].as_array().context("candidates")?;
    let find = |id: &str| rows.iter().find(|c| c["id"] == id).context("candidate");
    let selected = find("acceptance:exact")?;
    assert_eq!(selected["reason"], "PROPOSE");
    assert_eq!(selected["source"], "acceptance");
    assert_eq!(selected["profile"], "rust");
    assert_eq!(find("acceptance:partial")?["reason"], "PROCESSED");
    assert!(
        rows.iter()
            .any(|c| c["source"] == "clippy::missing_const_for_fn" && c["reason"] == "PROPOSE")
    );
    assert_eq!(report["result"], "SELECT");
    assert_eq!(report["selected"], config["goals"][1]["title"]);
    assert_eq!(before["ranking"][0]["issue"], report["selected"]);
    assert_eq!(before["selected"], selected["id"]);
    assert_eq!(selection["selected"], selected["id"]);
    assert_eq!(selection["profile"], swdf::digest(&config));
    assert_eq!(selection["measurement"], swdf::digest(before));
    assert_eq!(report["selectionRef"], swdf::digest(selection));

    let order = &selected["order"];
    assert!(swdf::valid("order", order));
    assert_eq!(order["repo"], config["github"]["id"]);
    assert_eq!(order["target"], config["github"]["branch"]);
    assert_eq!(order["base"], base);
    assert_eq!(
        order["workId"],
        swdf::digest(&json!([
            selected["cause"],
            selection["profile"],
            selection["measurement"]
        ]))
    );
    assert_eq!(order["files"], config["files"]);
    assert_eq!(order["problem"], report["selected"]);
    assert_eq!(order["criteria"][0]["given"], selection["measurement"]);
    assert_eq!(order["criteria"][0]["when"], selected["id"]);
    assert!(!repo.join("target").exists());
    assert!(git(&repo, &["status", "--porcelain"], None)?.is_empty());
    Ok(())
}

#[cfg(feature = "typescript")]
#[test]
fn typescript_profiles_reject_apply_and_require_a_host_for_delegation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = dir.path().join("profile.json");
    let local = json!({"kind":"typescript","mode":"local"});
    let delegated = json!({"kind":"typescript","mode":"delegated","delegation":"a".repeat(64)});
    let base = "b".repeat(40);
    let apply = ["--apply", base.as_str()];
    for (config, args, reason) in [
        (&local, apply.as_slice(), "APPLY_NOT_ALLOWED"),
        (&delegated, apply.as_slice(), "APPLY_NOT_ALLOWED"),
        (&delegated, &[], "HOST_REQUIRED"),
    ] {
        fs::write(&profile, config.to_string())?;
        let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", dir.path())
            .args(["worker", "--profile", "profile.json"])
            .args(args)
            .output()?;
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(String::from_utf8(output.stderr)?.trim(), reason);
        assert_eq!(fs::read_to_string(&profile)?, config.to_string());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    }
    Ok(())
}

fn plan_fixture() -> Result<(tempfile::TempDir, String)> {
    let dir = tempfile::tempdir()?;
    let git = env::split_paths(&env::var_os("PATH").context("PATH")?)
        .map(|dir| dir.join("git"))
        .find(|path| path.is_file())
        .context("git")?;
    symlink(git.canonicalize()?, dir.path().join("git"))?;
    let base = swdf::candidate_git::init_fixture(
        &dir.path().join("repo"),
        &json!({"src/candidate.rs":"fn candidate() {}\n","tests/candidate.rs":"fn example() {}\n"}),
    )?;
    fs::write(
        dir.path().join("plan.md"),
        r#"# Candidate
```swdf-plan
{"id":"candidate-type-v1","files":["src/candidate.rs","tests/candidate.rs"]}
```
"#,
    )?;
    Ok((dir, base))
}

fn run_plan(dir: &tempfile::TempDir, args: &[&str], error: Option<&str>) -> Result<Value> {
    use swdf::candidate_git::git;
    let repo = dir.path().join("repo");
    let refs = git(&repo, &["show-ref"], None)?;
    let before = git(&repo, &["status", "--porcelain"], None)?;
    let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
        .current_dir(&repo)
        .env_clear()
        .env("PATH", dir.path())
        .args(["worker", "--plan", "../plan.md"])
        .args(args)
        .output()?;
    assert_eq!(git(&repo, &["show-ref"], None)?, refs);
    assert_eq!(git(&repo, &["status", "--porcelain"], None)?, before);
    assert!(!repo.join("target").exists());
    let stderr = String::from_utf8(output.stderr)?;
    assert_eq!(output.status.success(), error.is_none(), "{stderr}");
    if let Some(reason) = error {
        assert!(stderr.contains(reason), "{stderr}");
        assert!(output.stdout.is_empty());
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn plan_preview_selects_only_the_declared_task_on_a_clean_base() -> Result<()> {
    let (dir, base) = plan_fixture()?;
    let report = run_plan(&dir, &[], None)?;
    assert_eq!(report["result"], "SELECT");
    assert_eq!(report["base"], base);
    assert_eq!(
        report["files"],
        json!(["src/candidate.rs", "tests/candidate.rs"])
    );
    run_plan(&dir, &["--apply", &base], Some("PLAN_ARGUMENTS"))?;
    run_plan(&dir, &["--base", &"a".repeat(40)], Some("CHECKOUT"))?;
    let plan = dir.path().join("plan.md");
    let approved = fs::read_to_string(&plan)?;
    fs::write(&plan, approved.replace("src/candidate.rs", "src/main.rs"))?;
    run_plan(&dir, &[], Some("PLAN_SCOPE"))?;
    fs::write(plan, approved)?;
    let source = dir.path().join("repo/src/candidate.rs");
    fs::write(&source, "local changes")?;
    run_plan(&dir, &[], Some("CHECKOUT"))?;
    assert_eq!(fs::read_to_string(source)?, "local changes");
    Ok(())
}

#[test]
fn prepared_plan_edits_reject_other_files_and_invalid_json_without_writing() -> Result<()> {
    let (dir, base) = plan_fixture()?;
    for (edits, reason) in [
        (
            r#"{"edits":[{"file":"src/main.rs","old":"a","new":"b"}]}"#,
            "SCOPE",
        ),
        (r#"{"edits":"invalid"}"#, "CODEX_ANSWER"),
        ("{", "at line"),
    ] {
        fs::write(dir.path().join("edits.json"), edits)?;
        run_plan(
            &dir,
            &["--base", &base, "--edits", "../edits.json"],
            Some(reason),
        )?;
    }
    Ok(())
}

#[test]
fn plan_proposals_need_an_unchanged_reviewed_patch_before_any_build_or_write() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    use swdf::candidate_git::{git, init_fixture};

    let (dir, _) = plan_fixture()?;
    let repo = dir.path().join("review");
    let src = r#"struct Module<'a> { result_type: &'a str }
fn input() {
    assert!(m.result_type == "boolean");
    required_types[file] = m.result_type.into();
    actual_types[file] = actual_type.into();
}
"#;
    let typed = r#"enum ExprType { Boolean, Number, }
struct Module { result_type: ExprType, }
fn type_of() -> Result<ExprType> { Ok(ExprType::Boolean) }
fn expression<'a>() -> Result<(&'a str, ExprType, usize)> {
    assert!(kind == self.result_type);
    Ok((s, ExprType::Number, 1))
}
fn input() {
    assert!(m.result_type == ExprType::Boolean);
    required_types[file] = m.result_type.as_str().into();
    actual_types[file] = actual_type.as_str().into();
}
"#;
    let anchor = "    assert!(true);\n";
    let test = format!("#[test]\nfn sample() {{\n{anchor}}}\n");
    init_fixture(
        &repo,
        &json!({"src/candidate.rs":src,"tests/candidate.rs":test,
            "verify.sh":"#!/bin/sh\nset -e\n/usr/bin/grep -q 'enum ExprType' src/candidate.rs\n/usr/bin/grep -q returnType tests/candidate.rs\necho '1 runtime tests passed, A01-A66 represented locally'\n"}),
    )?;
    fs::set_permissions(repo.join("verify.sh"), fs::Permissions::from_mode(0o755))?;
    git(&repo, &["add", "verify.sh"], None)?;
    git(
        &repo,
        &["commit", "-m", "Enable the verification fixture"],
        None,
    )?;
    let base = git(&repo, &["rev-parse", "HEAD"], None)?.trim().to_owned();
    let extra = r#"    assert_eq!(a["static"]["type"]["expected"], b["actual"]);
    assert_eq!(a["returnType"], "boolean");
    assert_eq!(b["returnType"], "number");
    assert_eq!(reason, "SCOPE");
"#;
    let proposal = json!({"edits":[
        {"file":"src/candidate.rs","old":src,"new":typed},
        {"file":"tests/candidate.rs","old":anchor,"new":format!("{anchor}{extra}")},
    ]});
    fs::write(dir.path().join("edits.json"), proposal.to_string())?;
    let codex = dir.path().join("codex");
    fs::write(
        &codex,
        r#"#!/bin/sh
case " $* " in *" --sandbox read-only "*) ;; *) exit 1 ;; esac
/usr/bin/grep -q 'candidate-type-v1' || exit 1
/bin/cat "$HOME/edits.json" > answer.json
"#,
    )?;
    fs::set_permissions(&codex, fs::Permissions::from_mode(0o700))?;
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(&repo)
            .env_clear()
            .env("HOME", dir.path())
            .env("PATH", dir.path())
            .args(["worker", "--plan", "../plan.md", "--base", &base])
            .args(args)
            .output()
    };
    let output = run(&[])?;
    fs::remove_file(codex)?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(report["result"], "PROPOSED");
    let review = report["review"].as_str().context("review")?;
    let patch = report["patch"].as_str().context("patch")?;
    git(&repo, &["apply", "--check", patch], None)?;
    let diff = fs::read_to_string(patch)?;
    let plan = dir.path().join("plan.md");
    let original = fs::read_to_string(&plan)?;
    for change in ["plan", "patch"] {
        if change == "plan" {
            fs::write(&plan, format!("{original}changed"))?;
        } else {
            fs::write(&plan, &original)?;
            fs::write(patch, "changed")?;
        }
        let failed = run(&["--verify", review, "--write"])?;
        assert!(!failed.status.success());
        assert!(String::from_utf8(failed.stderr)?.contains("REVIEW_CHANGED"));
        assert!(git(&repo, &["diff", &base], None)?.is_empty());
    }
    fs::write(patch, &diff)?;
    let cargo = dir.path().join("cargo");
    fs::write(&cargo, "#!/bin/sh\nexit 1\n")?;
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o700))?;
    let failed = run(&["--verify", review, "--write"])?;
    assert!(!failed.status.success());
    assert!(String::from_utf8(failed.stderr)?.contains("BASELINE"));
    assert!(git(&repo, &["diff", &base], None)?.is_empty());
    fs::write(
        &cargo,
        "#!/bin/sh\necho 'test result: ok. 1 passed; 0 failed; 0 ignored;'\n",
    )?;
    for (args, expected) in [
        (vec!["--verify", review], "REVIEW_READY"),
        (vec!["--verify", review, "--write"], "WRITTEN"),
    ] {
        let checked = run(&args)?;
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&checked.stdout)?["result"],
            expected
        );
        let changes = git(&repo, &["diff", "--full-index", &base], None)?;
        assert_eq!(changes, if expected == "WRITTEN" { &diff } else { "" });
    }
    assert!(git(&repo, &["diff", "--cached", &base], None)?.is_empty());
    git(
        &repo,
        &["commit", "-am", "Record the verified refactoring"],
        None,
    )?;
    let migrated = git(&repo, &["rev-parse", "HEAD"], None)?;
    for args in [vec![], vec!["--base", migrated.trim()]] {
        let output = Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(&repo)
            .env_clear()
            .env("PATH", dir.path())
            .args(["worker", "--plan", "../plan.md"])
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout)?["result"],
            "IDLE"
        );
    }
    Ok(())
}
