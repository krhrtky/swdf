use anyhow::{Context, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

const PRIVATE: &str = "SWDF_PRIVATE_732901";
const WATCH: &str = ".local/state/swdf/watch";

struct Lab {
    home: TempDir,
    work: TempDir,
}

impl Lab {
    fn new() -> Result<Self> {
        let home = tempdir()?;
        fs::set_permissions(home.path(), fs::Permissions::from_mode(0o700))?;
        Ok(Self {
            home,
            work: tempdir()?,
        })
    }

    fn run(&self, args: &[&str]) -> Result<Output> {
        Ok(Command::new(env!("CARGO_BIN_EXE_swdf"))
            .current_dir(self.work.path())
            .env_clear()
            .env("HOME", self.home.path())
            .env("PATH", self.work.path())
            .env("PRIVATE_MARKER", PRIVATE)
            .args(args)
            .output()?)
    }

    fn events(&self) -> Result<Vec<Value>> {
        let cwd = self.work.path().canonicalize()?;
        let watch = self.home.path().join(WATCH);
        let scope = watch.join(format!(
            "{:x}",
            Sha256::digest(cwd.as_os_str().as_encoded_bytes())
        ));
        for dir in [&watch, &scope] {
            assert_eq!(dir.metadata()?.permissions().mode() & 0o7777, 0o700);
        }
        let mut entries = fs::read_dir(scope)?;
        let path = entries.next().context("missing observation")??.path();
        assert!(entries.next().is_none());
        assert_eq!(path.metadata()?.permissions().mode() & 0o7777, 0o600);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("run file")?;
        let id = name.strip_suffix(".jsonl").context("JSON Lines")?;
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        let text = fs::read_to_string(&path)?;
        assert!(!text.contains(PRIVATE));
        assert!(text.ends_with('\n'));
        let rows = text
            .lines()
            .map(serde_json::from_str)
            .collect::<Result<Vec<Value>, _>>()?;
        for (n, row) in rows.iter().enumerate() {
            assert_eq!(row["v"], 1);
            assert_eq!(row["run"], id);
            assert_eq!(row["seq"], n + 1);
        }
        assert_eq!(rows[0]["type"], "start");
        assert_eq!(rows.last().context("end")?["type"], "end");
        Ok(rows)
    }
}

#[test]
fn piped_tui_prints_plain_usage_and_rejects_ambiguous_run_ids() -> Result<()> {
    let lab = Lab::new()?;
    for args in [&["tui"][..], &["tui", "34fae210000000000000000000000001"]] {
        let output = lab.run(args)?;
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert!(!output.stdout.contains(&0x1b));
        assert!(String::from_utf8(output.stdout)?.contains("TTY"));
    }
    for id in [
        "34fae210",
        "../run.jsonl",
        "34FAE210000000000000000000000001",
    ] {
        assert_eq!(lab.run(&["tui", id])?.status.code(), Some(1));
    }
    assert!(fs::read_dir(lab.home.path())?.next().is_none());
    Ok(())
}

#[test]
fn recording_is_opt_in_and_preserves_worker_output_even_if_storage_is_unsafe() -> Result<()> {
    let lab = Lab::new()?;
    let plain = lab.run(&["worker", "--capabilities"])?;
    assert!(plain.status.success());
    assert!(fs::read_dir(lab.home.path())?.next().is_none());
    let recorded = || lab.run(&["--record", "worker", "--capabilities"]);
    assert_eq!(recorded()?, plain);
    let original = lab.events()?;
    assert_eq!(original[0]["apply"], false);
    assert_eq!(original.last().context("completion")?["result"], "SUCCESS");
    let watch = lab.home.path().join(WATCH);
    fs::set_permissions(&watch, fs::Permissions::from_mode(0o755))?;
    assert_eq!(recorded()?, plain);
    assert_eq!(watch.metadata()?.permissions().mode() & 0o7777, 0o755);
    fs::set_permissions(&watch, fs::Permissions::from_mode(0o700))?;
    assert_eq!(lab.events()?, original);
    assert!(fs::read_dir(lab.work.path())?.next().is_none());
    Ok(())
}

#[test]
fn write_requests_are_visible_even_when_the_plan_cannot_be_loaded() -> Result<()> {
    for write in [false, true] {
        let lab = Lab::new()?;
        let mut args = vec![
            "--record", "worker", "--plan", PRIVATE, "--base", "base", "--verify", "id",
        ];
        if write {
            args.push("--write");
        }
        assert!(!lab.run(&args)?.status.success());
        let events = lab.events()?;
        assert_eq!(events[0]["mode"], "plan");
        assert_eq!(events[0]["apply"], write);
        assert_eq!(events.last().context("failure")?["result"], "ERROR");
    }
    Ok(())
}

#[test]
fn failed_profile_retains_its_error_without_recording_the_raw_input() -> Result<()> {
    let lab = Lab::new()?;
    fs::write(
        lab.work.path().join(PRIVATE),
        format!(r#"{{"kind":"{PRIVATE}"}}"#),
    )?;
    let plain = lab.run(&["worker", "--profile", PRIVATE])?;
    assert_eq!(plain.status.code(), Some(1));
    assert_eq!(
        lab.run(&["--record", "worker", "--profile", PRIVATE])?,
        plain
    );
    let events = lab.events()?;
    let end = events.last().context("failure")?;
    assert!(matches!(end["result"].as_str(), Some("ERROR" | "FAILURE")));
    Ok(())
}

#[test]
fn self_measurement_tracks_every_probe_and_preserves_expected_rejections() -> Result<()> {
    let lab = Lab::new()?;
    let output = lab.run(&["--record", "worker", "--self"])?;
    assert!(output.status.success(), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout)?;
    let rows = lab.events()?;
    let children: Vec<_> = rows.iter().filter(|r| r["type"] == "child").collect();
    let exits: Vec<_> = rows.iter().filter(|r| r["type"] == "exit").collect();
    assert_eq!(children.len(), 20);
    assert_eq!(exits.len(), 20);
    for (role, count) in [("CONTROL", 5), ("ARGUMENTS", 9), ("INPUT", 6)] {
        assert_eq!(children.iter().filter(|r| r["role"] == role).count(), count);
    }
    for (index, child) in children.iter().enumerate() {
        assert_eq!(child["id"], index + 1);
        assert_eq!(child["program"], "target");
        assert!(child["pid"].as_u64().is_some_and(|p| p > 0));
        let exit = exits
            .iter()
            .find(|e| e["id"] == child["id"])
            .context("child exit")?;
        assert!(exit["seq"].as_u64() > child["seq"].as_u64());
        assert!(exit["durationMs"].is_u64());
        assert!(matches!(exit["code"].as_u64(), Some(0 | 1)));
    }
    assert!(exits.iter().any(|e| e["code"] == 1));
    let measurement = rows
        .iter()
        .find(|r| r["type"] == "measurement")
        .context("measurement")?;
    assert_eq!(measurement["choice"], report["result"]);
    for field in ["controls", "arguments", "input"] {
        assert_eq!(measurement[field], report["before"][field]);
    }
    assert_eq!(rows.last().context("completion")?["result"], "SUCCESS");
    assert!(fs::read_dir(lab.work.path())?.next().is_none());
    Ok(())
}
