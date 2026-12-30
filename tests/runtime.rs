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
    fs::copy(env!("CARGO_BIN_EXE_swdf"), &program)?;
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
