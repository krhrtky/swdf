use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const MAIN: &str = "refs/heads/main";
const IMPORT: &str = "refs/swdf/import";
const PAGER: &str = "src/pager.ts";
const INITIAL_REASON: &str = "Reproduce an invalid final transition\n";
const MAX_SOURCE_BYTES: usize = 65_536;

pub(super) fn source_name(path: &str) -> Result<&str> {
    let name = path.strip_prefix("src/").context("SCOPE")?;
    let stem = name.strip_suffix(".ts").context("SCOPE")?;
    ensure!(
        !stem.is_empty()
            && stem
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "SCOPE"
    );
    Ok(name)
}

fn check_source(source: &str) -> Result<()> {
    ensure!(
        source.len() <= MAX_SOURCE_BYTES && !source.contains('\0'),
        "INVALID_SOURCE"
    );
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub head: String,
    pub tree: String,
    pub parents: Vec<String>,
}

pub struct Repository(PathBuf);

type Entries = BTreeMap<String, String>;

struct Trees {
    root: Entries,
    src: Entries,
}

impl Trees {
    fn target(&self, file: &str) -> Result<Option<&str>> {
        let name = source_name(file)?;
        let Some(entry) = self.src.get(name) else {
            return Ok(None);
        };
        ensure!(
            self.src
                .keys()
                .filter(|n| n.eq_ignore_ascii_case(name))
                .count()
                == 1,
            "CASE_COLLISION"
        );
        Ok(Some(entry.strip_prefix("100644 blob ").context("SCOPE")?))
    }
}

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

    fn command(&self) -> Result<Command> {
        let mut git = Command::new("git");
        git.env_clear()
            .env("PATH", std::env::var_os("PATH").context("PATH")?)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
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
                "-c",
                "core.quotePath=true",
            ]);
        Ok(git)
    }

    fn git(&self, args: &[&str], input: &str) -> Result<String> {
        let mut child = self
            .command()?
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

    pub fn import_github(
        &self,
        repository: &str,
        expected_head: &str,
        deadline: u64,
    ) -> Result<()> {
        crate::discovery::repository_parts(repository)?;
        ensure!(
            expected_head.len() == 40
                && expected_head
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "INVALID_OID"
        );
        let keys = self.git(
            &[
                "config",
                "--local",
                "--no-includes",
                "--name-only",
                "--list",
            ],
            "",
        )?;
        ensure!(
            keys.lines().all(|key| matches!(
                key,
                "core.repositoryformatversion"
                    | "core.filemode"
                    | "core.bare"
                    | "core.ignorecase"
                    | "core.precomposeunicode"
            )) && self.git(&["for-each-ref", "--count=1"], "")?.is_empty(),
            "NEW_REPOSITORY_REQUIRED"
        );
        let token = std::env::var("SWDF_GITHUB_TOKEN")
            .ok()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .context("GITHUB_TOKEN_REQUIRED")?;
        let authorization = STANDARD.encode(format!("x-access-token:{token}"));
        let start = Instant::now();
        let timeout = Duration::from_secs(deadline)
            .checked_sub(SystemTime::now().duration_since(UNIX_EPOCH)?)
            .context("GITHUB_FETCH_TIMEOUT")?;
        let mut child = self
            .command()?
            .env("HOME", "/dev/null")
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "http.https://github.com/.extraHeader")
            .env(
                "GIT_CONFIG_VALUE_0",
                format!("Authorization: Basic {authorization}"),
            )
            .env("GIT_HTTP_LOW_SPEED_LIMIT", "1")
            .env(
                "GIT_HTTP_LOW_SPEED_TIME",
                timeout.as_secs().max(1).to_string(),
            )
            .args([
                "-c",
                "http.followRedirects=false",
                "-c",
                "credential.helper=",
                "-c",
                "fetch.fsckObjects=true",
                "fetch",
                "--depth=1",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
                &format!("https://github.com/{repository}.git"),
                &format!("{MAIN}:{IMPORT}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .context("GITHUB_FETCH_FAILED")?;
        loop {
            if start.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                bail!("GITHUB_FETCH_TIMEOUT");
            }
            if let Some(status) = child.try_wait()? {
                ensure!(status.success(), "GITHUB_FETCH_FAILED");
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        self.finish_import(expected_head)
    }

    fn finish_import(&self, expected_head: &str) -> Result<()> {
        let fetched = self.git(&["rev-parse", "--verify", IMPORT], "")?;
        let fetched = fetched.trim();
        if fetched != expected_head {
            self.git(&["update-ref", "--no-deref", "-d", IMPORT, fetched], "")?;
            bail!("BASE_MISMATCH");
        }
        self.read(fetched)?;
        self.git(
            &["update-ref", "--no-deref", "--stdin"],
            &format!("create {MAIN} {fetched}\ndelete {IMPORT} {fetched}\n"),
        )?;
        Ok(())
    }

    pub fn read(&self, head: &str) -> Result<Commit> {
        ensure!(
            head.len() == 40 && head.bytes().all(|c| c.is_ascii_hexdigit()),
            "INVALID_OID"
        );
        let info = self.git(
            &[
                "show",
                "--no-patch",
                "--no-notes",
                "--format=%H %T %P",
                head,
            ],
            "",
        )?;
        let mut ids = info.split_whitespace();
        ensure!(ids.next() == Some(head), "INVALID_COMMIT");
        Ok(Commit {
            head: head.to_owned(),
            tree: ids.next().context("missing tree")?.to_owned(),
            parents: ids.map(String::from).collect(),
        })
    }

    pub fn tip(&self) -> Result<String> {
        Ok(self
            .git(&["rev-parse", "--verify", MAIN], "")?
            .trim()
            .to_owned())
    }

    pub fn contains(&self, head: &str) -> Result<bool> {
        self.read(head)?;
        let tip = self.tip()?;
        Ok(self.git(&["merge-base", head, &tip], "")?.trim() == head)
    }

    pub fn source(&self, head: &str) -> Result<String> {
        self.source_at(head, PAGER)
    }

    pub fn source_at(&self, head: &str, file: &str) -> Result<String> {
        self.source_if_present(head, file)?.context("SCOPE")
    }

    pub fn source_if_present(&self, head: &str, file: &str) -> Result<Option<String>> {
        source_name(file)?;
        let Some(trees) = self.trees(head)? else {
            return Ok(None);
        };
        trees
            .target(file)?
            .map(|blob| self.read_source(blob))
            .transpose()
    }

    fn read_source(&self, blob: &str) -> Result<String> {
        let bytes = self.git(&["cat-file", "-s", blob], "")?;
        ensure!(
            bytes.trim().parse::<usize>()? <= MAX_SOURCE_BYTES,
            "INVALID_SOURCE"
        );
        let source = self.git(&["cat-file", "blob", blob], "")?;
        check_source(&source)?;
        Ok(source)
    }

    fn entries(&self, tree: &str) -> Result<Entries> {
        let mut entries = Entries::new();
        for line in self.git(&["ls-tree", tree], "")?.lines() {
            let (meta, name) = line.split_once('\t').context("SCOPE")?;
            ensure!(entries.insert(name.into(), meta.into()).is_none(), "SCOPE");
        }
        Ok(entries)
    }

    fn trees(&self, head: &str) -> Result<Option<Trees>> {
        let mut root = self.entries(&self.read(head)?.tree)?;
        let Some(src) = root.remove("src") else {
            return Ok(None);
        };
        ensure!(
            !root.keys().any(|n| n.eq_ignore_ascii_case("src")),
            "CASE_COLLISION"
        );
        let src = self.entries(src.strip_prefix("040000 tree ").context("SCOPE")?)?;
        Ok(Some(Trees { root, src }))
    }

    fn write_entries(&self, entries: &Entries) -> Result<String> {
        let lines = entries
            .iter()
            .map(|(name, meta)| format!("{meta}\t{name}\n"))
            .collect::<String>();
        Ok(self.git(&["mktree"], &lines)?.trim().to_owned())
    }

    fn files(&self, head: &str) -> Result<BTreeMap<String, String>> {
        self.read(head)?;
        let entries = self.git(&["ls-tree", "-r", "-t", "-z", head], "")?;
        let mut files = BTreeMap::new();
        let mut names = BTreeSet::new();
        for entry in entries.split_terminator('\0') {
            let (meta, path) = entry.split_once('\t').context("SCOPE")?;
            if path == "src" && meta.starts_with("040000 tree ") {
                continue;
            }
            let blob = meta.strip_prefix("100644 blob ").context("SCOPE")?;
            let name = source_name(path)?;
            ensure!(names.insert(name.to_ascii_lowercase()), "CASE_COLLISION");
            files.insert(path.to_owned(), blob.to_owned());
        }
        ensure!(!files.is_empty(), "EMPTY_REPOSITORY");
        Ok(files)
    }

    fn blob(&self, source: &str) -> Result<String> {
        check_source(source)?;
        Ok(self
            .git(&["hash-object", "-w", "--stdin"], source)?
            .trim()
            .to_owned())
    }

    fn tree(&self, files: &BTreeMap<String, String>) -> Result<String> {
        let mut entries = String::new();
        for (path, blob) in files {
            let name = source_name(path)?;
            entries.push_str(&format!("100644 blob {blob}\t{name}\n"));
        }
        let src = self.git(&["mktree"], &entries)?;
        Ok(self
            .git(&["mktree"], &format!("040000 tree {}\tsrc\n", src.trim()))?
            .trim()
            .to_owned())
    }

    fn commit(&self, tree: &str, parents: &[&str], message: &str) -> Result<Commit> {
        let mut args = vec!["commit-tree", tree];
        for parent in parents {
            args.extend(["-p", parent]);
        }
        let head = self.git(&args, message)?;
        self.read(head.trim())
    }

    pub fn pinned(&self, reference: &str, commit: &Commit) -> Result<bool> {
        let saved = self.git(
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)%(symref)",
                reference,
            ],
            "",
        )?;
        ensure!(
            saved.is_empty() || saved == format!("{reference} {}\n", commit.head),
            "IMMUTABLE_REF"
        );
        Ok(!saved.is_empty())
    }

    fn pin(&self, reference: &str, commit: &Commit, base: Option<&str>) -> Result<()> {
        let command = if self.pinned(reference, commit)? {
            "verify"
        } else {
            "create"
        };
        let guard = base
            .map(|oid| format!("verify {MAIN} {oid}\n"))
            .unwrap_or_default();
        self.git(
            &["update-ref", "--no-deref", "--stdin"],
            &format!("{guard}{command} {reference} {}\n", commit.head),
        )?;
        Ok(())
    }

    pub fn seed(&self, files: &BTreeMap<String, String>) -> Result<Commit> {
        self.initial(files, INITIAL_REASON)
    }

    fn initial(&self, files: &BTreeMap<String, String>, message: &str) -> Result<Commit> {
        ensure!(!files.is_empty(), "EMPTY_REPOSITORY");
        let mut names = BTreeSet::new();
        for path in files.keys() {
            ensure!(
                names.insert(source_name(path)?.to_ascii_lowercase()),
                "CASE_COLLISION"
            );
        }
        let blobs = files
            .iter()
            .map(|(path, source)| Ok((path.clone(), self.blob(source)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let initial = self.commit(&self.tree(&blobs)?, &[], message)?;
        ensure!(self.files(&initial.head)? == blobs, "SCOPE");
        self.pin(MAIN, &initial, None)?;
        Ok(initial)
    }

    pub fn freeze(
        &self,
        source: &str,
        base: Option<&str>,
        reference: &str,
        message: &str,
    ) -> Result<Commit> {
        if let Some(base) = base {
            return self.freeze_at(PAGER, source, base, reference, message);
        }
        ensure!(reference == MAIN, "SCOPE");
        self.initial(
            &BTreeMap::from([(PAGER.to_owned(), source.to_owned())]),
            message,
        )
    }

    pub fn freeze_at(
        &self,
        file: &str,
        source: &str,
        base: &str,
        reference: &str,
        message: &str,
    ) -> Result<Commit> {
        let name = source_name(file)?;
        ensure!(reference.starts_with("refs/swdf/"), "SCOPE");
        self.git(&["check-ref-format", reference], "")?;
        ensure!(self.tip()? == base, "BASE_MISMATCH");
        let mut trees = self.trees(base)?.context("SCOPE")?;
        let target = trees.target(file)?.context("SCOPE")?;
        let blob = self.blob(source)?;
        ensure!(target != blob, "EMPTY_CHANGE");
        trees.src.insert(name.into(), format!("100644 blob {blob}"));
        let src = self.write_entries(&trees.src)?;
        trees
            .root
            .insert("src".into(), format!("040000 tree {src}"));
        let result = self.commit(&self.write_entries(&trees.root)?, &[base], message)?;
        self.verify_scope(base, &result.head, file)?;
        ensure!(self.source_at(&result.head, file)? == source, "SOURCE");
        self.pin(reference, &result, Some(base))?;
        Ok(result)
    }

    pub fn verify_scope(&self, base: &str, head: &str, file: &str) -> Result<()> {
        source_name(file)?;
        ensure!(self.read(head)?.parents == [base], "PARENT");
        ensure!(self.changed_file(base, head)? == file, "SCOPE");
        Ok(())
    }

    fn changed_file(&self, base: &str, head: &str) -> Result<String> {
        let before = self.trees(base)?.context("SCOPE")?;
        let after = self.trees(head)?.context("SCOPE")?;
        ensure!(
            before.root == after.root && before.src.keys().eq(after.src.keys()),
            "SCOPE"
        );
        let mut changed = after
            .src
            .iter()
            .filter(|(name, entry)| before.src.get(*name) != Some(*entry));
        let (name, _) = changed.next().context("EMPTY_CHANGE")?;
        ensure!(changed.next().is_none(), "SCOPE");
        let path = format!("src/{name}");
        for trees in [&before, &after] {
            let blob = trees.target(&path)?.context("SCOPE")?;
            self.read_source(blob)?;
        }
        Ok(path)
    }

    pub fn merge(&self, base: &str, candidate: &Commit) -> Result<Commit> {
        ensure!(self.tip()? == base, "BASE_MISMATCH");
        ensure!(
            candidate.parents == [base] && self.read(&candidate.head)? == *candidate,
            "PARENT"
        );
        self.changed_file(base, &candidate.head)?;
        let merged = self.commit(
            &candidate.tree,
            &[base, &candidate.head],
            "Integrate the verified change\n",
        )?;
        self.git(&["update-ref", "--no-deref", MAIN, &merged.head, base], "")?;
        Ok(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = "src/Search_2-v1.ts";
    const REF_A: &str = "refs/swdf/101/A/1";
    const REF_B: &str = "refs/swdf/101/B/1";

    fn seed_files() -> BTreeMap<String, String> {
        BTreeMap::from([
            (PAGER.into(), "export const canNext = true;\n".into()),
            (SEARCH.into(), "export const isLast = false;\n".into()),
        ])
    }

    #[test]
    fn existing_pager_base_remains_the_same_git_object() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = Repository::open(dir.path(), true)?;
        let original = super::super::checks::source(super::super::checks::ORIGINAL);
        let root = repo.freeze(&original, None, MAIN, INITIAL_REASON)?;
        assert_eq!(root.head, "1097ca7dd4962f66a63a4a02c8a261156a76f0a9");
        assert_eq!(
            repo.seed(&BTreeMap::from([(PAGER.into(), original)]))?,
            root
        );
        Ok(())
    }

    #[test]
    fn imported_main_must_match_the_observed_commit_and_only_the_selected_file_may_change()
    -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = Repository::open(dir.path(), true)?;
        let readme = repo.blob("# Example\n")?;
        let file = repo.blob("export const answer = 41;\n")?;
        let bytes = repo.git(&["hash-object", "-w", "--stdin"], "image\0data")?;
        let assets = repo.git(
            &["mktree"],
            &format!("100644 blob {}\timage.bin\n", bytes.trim()),
        )?;
        let src = repo.git(&["mktree"], &format!(
            "100644 blob {file}\tpager.ts\n040000 tree {}\tassets\n100755 blob {readme}\tbuild.sh\n",
            assets.trim()
        ))?;
        let root = repo.git(
            &["mktree"],
            &format!(
                "100644 blob {readme}\tREADME.md\n040000 tree {}\t資料\n040000 tree {}\tsrc\n",
                assets.trim(),
                src.trim()
            ),
        )?;
        let base = repo.commit(root.trim(), &[], "initial project")?;
        repo.git(&["update-ref", IMPORT, &base.head], "")?;
        assert!(repo.finish_import(&"0".repeat(40)).is_err());
        assert!(repo.git(&["for-each-ref"], "")?.is_empty());
        repo.git(&["update-ref", IMPORT, &base.head], "")?;
        repo.finish_import(&base.head)?;
        assert_eq!(
            repo.git(&["for-each-ref", "--format=%(refname)"], "")?,
            format!("{MAIN}\n")
        );
        assert_eq!(repo.source_if_present(&base.head, SEARCH)?, None);
        assert_eq!(
            repo.source_at(&base.head, PAGER)?,
            "export const answer = 41;\n"
        );
        let fixed = "export const answer = 42;\n";
        let candidate = repo.freeze_at(PAGER, fixed, &base.head, REF_A, "fix answer")?;
        for path in ["README.md", "extra.txt"] {
            let mut entries = repo.entries(&candidate.tree)?;
            entries.insert(path.into(), format!("100644 blob {file}"));
            let wrong = repo.commit(
                &repo.write_entries(&entries)?,
                &[&base.head],
                "extra change",
            )?;
            assert!(repo.verify_scope(&base.head, &wrong.head, PAGER).is_err());
            assert!(repo.merge(&base.head, &wrong).is_err());
        }
        let merged = repo.merge(&base.head, &candidate)?;
        assert_eq!(repo.source_at(&merged.head, PAGER)?, fixed);
        assert_eq!(
            repo.git(
                &[
                    "diff-tree",
                    "-r",
                    "--no-commit-id",
                    "--name-only",
                    &base.head,
                    &merged.head
                ],
                ""
            )?,
            format!("{PAGER}\n")
        );
        Ok(())
    }

    #[test]
    fn an_unsafe_existing_target_cannot_be_read_or_replaced() -> Result<()> {
        for (mode, contents) in [
            ("120000", "../README.md".into()),
            ("100755", "executable".into()),
            ("100644", "binary\0data".into()),
            ("100644", "x".repeat(MAX_SOURCE_BYTES + 1)),
        ] {
            let dir = tempfile::tempdir()?;
            let repo = Repository::open(dir.path(), true)?;
            let blob = repo.git(&["hash-object", "-w", "--stdin"], &contents)?;
            let src = repo.git(
                &["mktree"],
                &format!("{mode} blob {}\tpager.ts\n", blob.trim()),
            )?;
            let tree = repo.git(&["mktree"], &format!("040000 tree {}\tsrc\n", src.trim()))?;
            let base = repo.commit(tree.trim(), &[], "unsafe target")?;
            repo.pin(MAIN, &base, None)?;
            assert!(repo.source_if_present(&base.head, PAGER).is_err());
            assert!(
                repo.freeze_at(PAGER, "replacement", &base.head, REF_A, "fix")
                    .is_err()
            );
            assert!(repo.git(&["for-each-ref", REF_A], "")?.is_empty());
            assert_eq!(repo.tip()?, base.head);
        }
        Ok(())
    }

    #[test]
    fn a39_each_merge_preserves_the_other_file_and_requires_the_current_base() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = Repository::open(dir.path(), true)?;
        let files = seed_files();
        let base = repo.seed(&files)?;
        assert_eq!(repo.seed(&files)?, base);
        let fixed_a = "export const canNext = false;\n";
        let fixed_b = "export const isLast = true;\n";
        let a = repo.freeze_at(PAGER, fixed_a, &base.head, REF_A, "first")?;
        assert_eq!(
            repo.freeze_at(PAGER, fixed_a, &base.head, REF_A, "first")?,
            a
        );
        assert!(
            repo.freeze_at(SEARCH, fixed_b, &base.head, REF_A, "other")
                .is_err()
        );
        assert!(repo.verify_scope(&base.head, &a.head, SEARCH).is_err());
        let first = repo.merge(&base.head, &a)?;
        assert_eq!(first.parents, [base.head.as_str(), a.head.as_str()]);
        assert_eq!(repo.source_at(&first.head, SEARCH)?, files[SEARCH]);
        assert!(
            repo.freeze_at(SEARCH, fixed_b, &base.head, REF_B, "second")
                .is_err()
        );
        assert!(repo.merge(&base.head, &a).is_err());
        assert!(repo.seed(&files).is_err());
        let b = repo.freeze_at(SEARCH, fixed_b, &first.head, REF_B, "second")?;
        let second = repo.merge(&first.head, &b)?;
        assert_eq!(second.parents, [first.head.as_str(), b.head.as_str()]);
        assert_eq!(repo.tip()?, second.head);
        assert!(repo.contains(&first.head)?);
        assert_eq!(repo.source_at(&second.head, PAGER)?, fixed_a);
        assert_eq!(repo.source_at(&second.head, SEARCH)?, fixed_b);
        repo.verify_scope(&first.head, &b.head, SEARCH)?;
        assert!(repo.verify_scope(&base.head, &b.head, SEARCH).is_err());
        Ok(())
    }

    #[test]
    fn r02_rejects_unapproved_paths_and_extra_changes_before_pinning() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let repo = Repository::open(dir.path(), true)?;
        let mut files = seed_files();
        files.insert("src/PAGER.ts".into(), "other".into());
        assert!(repo.seed(&files).is_err());
        let files = seed_files();
        let base = repo.seed(&files)?;
        for invalid in [
            "src/../pager.ts",
            "src/x/y.ts",
            "src/.ts",
            "src/pager.ts\n",
            "src/new.ts",
            "src/PAGER.ts",
            "/src/pager.ts",
            "src/a b.ts",
            "src/test.js",
        ] {
            assert!(repo.source_at(&base.head, invalid).is_err(), "{invalid}");
            assert!(
                repo.freeze_at(invalid, "new", &base.head, REF_A, "change")
                    .is_err(),
                "{invalid}"
            );
        }
        for invalid in [
            MAIN,
            "--help",
            "refs/swdf/not..valid",
            "refs/swdf/a\ncreate",
        ] {
            assert!(
                repo.freeze_at(PAGER, "new", &base.head, invalid, "change")
                    .is_err(),
                "{invalid}"
            );
        }
        assert!(
            repo.freeze_at(PAGER, &files[PAGER], &base.head, REF_A, "empty")
                .is_err()
        );
        assert!(
            repo.freeze_at(PAGER, "\0", &base.head, REF_A, "binary")
                .is_err()
        );
        let mut blobs = repo.files(&base.head)?;
        for blob in blobs.values_mut() {
            *blob = repo.blob("unexpected")?;
        }
        let wrong = repo.commit(&repo.tree(&blobs)?, &[&base.head], "two edits")?;
        assert!(repo.verify_scope(&base.head, &wrong.head, PAGER).is_err());
        assert!(repo.merge(&base.head, &wrong).is_err());
        assert_eq!(repo.tip()?, base.head);
        assert!(repo.git(&["for-each-ref", REF_A], "")?.is_empty());
        Ok(())
    }
}
