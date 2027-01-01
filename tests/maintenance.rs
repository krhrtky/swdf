use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::Path,
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};
use tempfile::tempdir;

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").context("PATH")?)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()?;
    ensure!(out.status.success(), "{out:?}");
    Ok(String::from_utf8(out.stdout)?)
}

fn prepare(source: &Path, state: &Path, answer: &str) -> Result<(Command, String)> {
    fs::create_dir(source.join("src"))?;
    fs::write(source.join(".gitignore"), "/target/\n")?;
    fs::write(
        source.join("rust-toolchain.toml"),
        include_bytes!("../rust-toolchain.toml"),
    )?;
    fs::create_dir(source.join(".cargo"))?;
    fs::write(
        source.join(".cargo/config.toml"),
        include_bytes!("../.cargo/config.toml"),
    )?;
    fs::write(
        source.join("Cargo.toml"),
        "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )?;
    fs::write(
        source.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"sample\"\nversion = \"0.1.0\"\n",
    )?;
    let file = source.join("src/lib.rs");
    let original =
        "pub fn answer() -> u8 { 41 }\n#[test]\nfn correct() { assert_eq!(answer(), 42); }\n";
    fs::write(&file, original)?;
    git(source, &["init", "-q", "--object-format=sha1"])?;
    git(source, &["add", "."])?;
    git(
        source,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-qm",
            "Reproduce the incorrect answer",
        ],
    )?;
    let base = git(source, &["rev-parse", "HEAD"])?;
    fs::write(&file, original.replace("41", answer))?;
    let patch = git(source, &["diff", "--binary", "--full-index", "HEAD"])?;
    fs::write(&file, original)?;
    fs::write(state.join("change.patch"), &patch)?;
    let mut command = Command::new(env!("CARGO_BIN_EXE_swdf"));
    command
        .arg("maintenance-watch")
        .arg(source)
        .arg(state)
        .arg(base.trim());
    Ok((command, hex::encode(Sha256::digest(patch.as_bytes()))))
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for_exit(worker: &mut Worker) -> Result<ExitStatus> {
    let start = Instant::now();
    loop {
        if let Some(status) = worker.0.try_wait()? {
            return Ok(status);
        }
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "worker did not exit"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn approved_patch_is_verified_only_in_the_checkout_and_worker_waits_for_stop() -> Result<()> {
    let source = tempdir()?;
    let state = tempdir()?;
    let (mut command, digest) = prepare(source.path(), state.path(), "42")?;
    let refs = git(source.path(), &["show-ref"])?;
    let mut worker = Worker(command.arg(digest).spawn()?);
    let start = Instant::now();
    let status = state.path().join("status.json");
    loop {
        ensure!(
            worker.0.try_wait()?.is_none(),
            "worker exited before verification"
        );
        ensure!(
            start.elapsed() < Duration::from_secs(60),
            "verification timed out"
        );
        if status.is_file()
            && serde_json::from_slice::<Value>(&fs::read(&status)?)?["status"] == "VERIFIED"
        {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let checkout = state.path().join("checkout");
    assert_eq!(git(&checkout, &["remote"])?, "");
    assert!(fs::read_to_string(state.path().join("test.log"))?.contains("1 passed; 0 failed"));
    assert_eq!(
        git(
            &checkout,
            &["diff", "--cached", "--binary", "--full-index", "HEAD"]
        )?,
        fs::read_to_string(state.path().join("change.patch"))?
    );
    assert!(worker.0.try_wait()?.is_none());
    let mut duplicate = Worker(command.spawn()?);
    assert_eq!(wait_for_exit(&mut duplicate)?.code(), Some(1));
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&status)?)?["status"],
        "VERIFIED"
    );
    fs::write(state.path().join("stop"), "")?;
    assert!(wait_for_exit(&mut worker)?.success());
    assert_eq!(git(source.path(), &["show-ref"])?, refs);
    assert_eq!(git(source.path(), &["status", "--porcelain"])?, "");
    Ok(())
}

#[test]
fn wrong_digest_rejects_the_patch_without_touching_the_source() -> Result<()> {
    let source = tempdir()?;
    let state = tempdir()?;
    let (mut command, _) = prepare(source.path(), state.path(), "42")?;
    let refs = git(source.path(), &["show-ref"])?;
    let mut worker = Worker(command.arg("0".repeat(64)).spawn()?);
    assert_eq!(wait_for_exit(&mut worker)?.code(), Some(1));
    assert!(!state.path().join("checkout").exists());
    assert!(!state.path().join("test.log").exists());
    assert_eq!(git(source.path(), &["show-ref"])?, refs);
    assert_eq!(git(source.path(), &["status", "--porcelain"])?, "");
    Ok(())
}

#[test]
fn failed_test_preserves_the_candidate_for_review_and_exits() -> Result<()> {
    let source = tempdir()?;
    let state = tempdir()?;
    let (mut command, digest) = prepare(source.path(), state.path(), "43")?;
    let mut worker = Worker(command.arg(digest).spawn()?);
    assert_eq!(wait_for_exit(&mut worker)?.code(), Some(1));
    let status: Value = serde_json::from_slice(&fs::read(state.path().join("status.json"))?)?;
    assert_eq!(status["status"], "FAILED");
    let log = fs::read_to_string(state.path().join("test.log"))?;
    assert!(log.contains("1 failed"), "{log}");
    assert!(fs::read_to_string(state.path().join("checkout/src/lib.rs"))?.contains("{ 43 }"));
    assert_eq!(git(source.path(), &["status", "--porcelain"])?, "");
    Ok(())
}
