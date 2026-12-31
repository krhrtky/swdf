use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub head: String,
    pub tree: String,
    pub parents: Vec<String>,
}

pub struct Repository(PathBuf);

impl Repository {
    pub fn open(dir: &Path, init: bool) -> Result<Self> {
        let repo = Self(dir.join("product.git"));
        if init {
            std::fs::create_dir(&repo.0)?;
            repo.git(
                &[
                    "init",
                    "--bare",
                    "--initial-branch=main",
                    "--template=",
                    "--object-format=sha1",
                ],
                "",
            )?;
        }
        ensure!(
            repo.0.is_dir() && !repo.0.is_symlink(),
            "MISSING_REPOSITORY"
        );
        Ok(repo)
    }

    fn git(&self, args: &[&str], input: &str) -> Result<String> {
        let mut child = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").context("PATH")?)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "Local SWDF")
            .env("GIT_AUTHOR_EMAIL", "local@example.invalid")
            .env("GIT_COMMITTER_NAME", "Local SWDF")
            .env("GIT_COMMITTER_EMAIL", "local@example.invalid")
            .env("GIT_AUTHOR_DATE", "@1800000000 +0000")
            .env("GIT_COMMITTER_DATE", "@1800000000 +0000")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .current_dir(&self.0)
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(input.as_bytes())?;
        let out = child.wait_with_output()?;
        ensure!(
            out.status.success(),
            "git {}: {}",
            args[0],
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?)
    }

    pub fn read(&self, head: &str) -> Result<Commit> {
        ensure!(
            head.len() == 40 && head.bytes().all(|c| c.is_ascii_hexdigit()),
            "INVALID_OID"
        );
        let info = self.git(&["show", "--no-patch", "--format=%T %P", head], "")?;
        let mut ids = info.split_whitespace();
        Ok(Commit {
            head: head.to_owned(),
            tree: ids.next().context("missing tree")?.to_owned(),
            parents: ids.map(String::from).collect(),
        })
    }

    pub fn tip(&self) -> Result<String> {
        Ok(self
            .git(&["rev-parse", "--verify", "refs/heads/main"], "")?
            .trim()
            .to_owned())
    }

    pub fn contains(&self, head: &str) -> Result<bool> {
        self.read(head)?;
        let tip = self.tip()?;
        Ok(self.git(&["merge-base", head, &tip], "")?.trim() == head)
    }

    pub fn source(&self, head: &str) -> Result<String> {
        self.read(head)?;
        self.git(&["cat-file", "blob", &format!("{head}:src/pager.ts")], "")
    }

    fn commit(&self, tree: &str, parents: &[&str], message: &str) -> Result<Commit> {
        let mut args = vec!["commit-tree", tree];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        let head = self.git(&args, message)?;
        self.read(head.trim())
    }

    pub fn freeze(
        &self,
        source: &str,
        base: Option<&str>,
        reference: &str,
        message: &str,
    ) -> Result<Commit> {
        let blob = self.git(&["hash-object", "-w", "--stdin"], source)?;
        let src = self.git(
            &["mktree"],
            &format!("100644 blob {}\tpager.ts\n", blob.trim()),
        )?;
        let tree = self.git(&["mktree"], &format!("040000 tree {}\tsrc\n", src.trim()))?;
        let result = self.commit(tree.trim(), base.as_slice(), message)?;
        let saved = self.git(&["for-each-ref", "--format=%(objectname)", reference], "")?;
        if saved.is_empty() {
            self.git(&["update-ref", reference, &result.head, ""], "")?;
        } else {
            ensure!(saved.trim() == result.head, "IMMUTABLE_REF");
        }
        ensure!(self.source(&result.head)? == source, "SOURCE");
        if let Some(parent) = base {
            ensure!(
                self.git(
                    &[
                        "diff-tree",
                        "--no-commit-id",
                        "--name-only",
                        "-r",
                        parent,
                        &result.head
                    ],
                    ""
                )? == "src/pager.ts\n",
                "SCOPE"
            );
        }
        Ok(result)
    }

    pub fn merge(&self, base: &str, candidate: &Commit) -> Result<Commit> {
        ensure!(
            candidate.parents == [base] && self.read(&candidate.head)? == *candidate,
            "PARENT"
        );
        let merged = self.commit(
            &candidate.tree,
            &[base, &candidate.head],
            "Integrate the verified pagination fix\n",
        )?;
        self.git(&["update-ref", "refs/heads/main", &merged.head, base], "")?;
        Ok(merged)
    }
}
