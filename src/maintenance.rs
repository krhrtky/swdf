use anyhow::{Context, Result, ensure};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn git(dir: &Path) -> Result<Command> {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .env_clear()
        .env("PATH", env::var_os("PATH").context("PATH")?)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args(["-c", "core.hooksPath=/dev/null"]);
    Ok(cmd)
}

fn output(cmd: &mut Command) -> Result<String> {
    let out = cmd.output()?;
    ensure!(
        out.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}

fn apply(dir: &Path, patch: &[u8]) -> Result<()> {
    let mut child = git(dir)?
        .args(["apply", "--index", "--whitespace=error", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    let written = child.stdin.take().context("PATCH_INPUT")?.write_all(patch);
    let result = child.wait()?;
    written?;
    ensure!(result.success(), "PATCH_REJECTED");
    Ok(())
}

fn check_candidate(repo: &Path, base: &str, tree: &str) -> Result<()> {
    ensure!(
        output(git(repo)?.args(["rev-parse", "HEAD"]))? == base
            && output(git(repo)?.arg("write-tree"))? == tree
            && git(repo)?.args(["diff", "--quiet"]).status()?.success()
            && output(git(repo)?.args(["ls-files", "--others", "--exclude-standard"]))?.is_empty(),
        "CANDIDATE_CHANGED"
    );
    Ok(())
}

struct Review<'a> {
    dir: &'a Path,
    base: &'a str,
    digest: &'a str,
}

impl Review<'_> {
    fn save_status(&self, status: &str, tree: Option<&str>) -> Result<serde_json::Value> {
        let event = json!({
            "status":status, "pid":std::process::id(),
            "at":SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            "base":self.base, "patchSha256":self.digest, "tree":tree,
        });
        let temp = self.dir.join("status.tmp");
        fs::File::create_new(&temp)?.write_all(&serde_json::to_vec_pretty(&event)?)?;
        fs::rename(temp, self.dir.join("status.json"))?;
        Ok(event)
    }

    fn record(&self, status: &str, tree: Option<&str>) -> Result<()> {
        println!("{}", self.save_status(status, tree)?);
        Ok(())
    }

    fn run(&self, source: &Path, repo: &Path, patch: &[u8]) -> Result<()> {
        let stop = self.dir.join("stop");
        ensure!(!stop.try_exists()?, "STOP_REQUESTED");
        self.record("PREPARING", None)?;
        output(
            git(self.dir)?
                .args([
                    "clone",
                    "--no-local",
                    "--no-checkout",
                    "--no-tags",
                    "--template=",
                    "--",
                ])
                .arg(source)
                .arg(repo),
        )?;
        output(git(repo)?.args(["remote", "remove", "origin"]))?;
        output(git(repo)?.args(["checkout", "--detach", self.base]))?;
        ensure!(
            output(git(repo)?.args(["rev-parse", "HEAD"]))? == self.base,
            "BASE_MISMATCH"
        );
        ensure!(!stop.try_exists()?, "STOP_REQUESTED");
        apply(repo, patch)?;
        let tree = output(git(repo)?.arg("write-tree"))?;
        self.record("APPLIED", Some(&tree))?;
        check_candidate(repo, self.base, &tree)?;

        ensure!(!stop.try_exists()?, "STOP_REQUESTED");
        let log = fs::File::create_new(self.dir.join("test.log"))?;
        let result = Command::new("cargo")
            .current_dir(repo)
            .env_clear()
            .env("PATH", env::var_os("PATH").context("PATH")?)
            .env("HOME", env::var_os("HOME").context("HOME")?)
            .env("CARGO_TARGET_DIR", self.dir.join("build"))
            .env("CARGO_PROFILE_TEST_DEBUG", "0")
            .env("CARGO_INCREMENTAL", "0")
            .args(["test", "--locked", "--offline"])
            .stdout(log.try_clone()?)
            .stderr(log)
            .status()?;
        ensure!(result.success(), "TEST_FAILED");
        check_candidate(repo, self.base, &tree)?;
        self.record("VERIFIED", Some(&tree))?;
        loop {
            for _ in 0..30 {
                if stop.try_exists()? {
                    return self.record("STOPPED", Some(&tree));
                }
                thread::sleep(Duration::from_secs(1));
            }
            check_candidate(repo, self.base, &tree)?;
            self.save_status("VERIFIED", Some(&tree))?;
        }
    }
}

pub fn watch(source: &Path, dir: &Path, base: &str, digest: &str) -> Result<()> {
    ensure!(
        base.len() == 40 && base.bytes().all(|b| b.is_ascii_hexdigit()),
        "INVALID_BASE"
    );
    let dir = dir.canonicalize()?;
    let source = source.canonicalize()?;
    ensure!(
        !dir.starts_with(&source) && source.join(".git").is_dir(),
        "INVALID_SOURCE"
    );
    let file = dir.join("change.patch");
    ensure!(file.symlink_metadata()?.is_file(), "INVALID_PATCH");
    let patch = fs::read(file)?;
    ensure!(
        hex::encode(Sha256::digest(&patch)) == digest,
        "PATCH_MISMATCH"
    );
    let repo = dir.join("checkout");
    fs::create_dir(&repo).context("NEW_CHECKOUT_REQUIRED")?;
    let review = Review {
        dir: &dir,
        base,
        digest,
    };
    let result = review.run(&source, &repo, &patch);
    if result.is_err() {
        review.record("FAILED", None)?;
    }
    result
}
