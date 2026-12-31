#![cfg(unix)]

use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::{env, fs, os::unix::fs::symlink, process::Command};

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
    assert_eq!(
        report["before"]["profile"]["controls"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(!repo.join("target").exists());
    assert!(git(&repo, &["status", "--porcelain"], None)?.is_empty());
    Ok(())
}
