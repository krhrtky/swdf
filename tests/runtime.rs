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
