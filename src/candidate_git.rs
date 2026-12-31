use crate::{
    call,
    runner::subprocess_as,
    watch::{Program, Role},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::{Command, Output},
};
use unicode_normalization::UnicodeNormalization;

const ZERO: &str = "0000000000000000000000000000000000000000";

fn command(repo: &Path) -> Command {
    let mut command = Command::new("git");
    command
        .current_dir(repo)
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "commit.gpgSign=false",
        ])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("TZ", "UTC");
    for role in ["AUTHOR", "COMMITTER"] {
        command
            .env(format!("GIT_{role}_NAME"), "SWDF")
            .env(format!("GIT_{role}_EMAIL"), "swdf@example.invalid");
    }
    command
}

#[cfg(test)]
thread_local! {
    pub(crate) static GIT_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub fn git_output(repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<Output> {
    git_output_as(repo, args, stdin, Role::Execute)
}

fn git_output_as(repo: &Path, args: &[&str], stdin: Option<&[u8]>, role: Role) -> Result<Output> {
    #[cfg(test)]
    GIT_CALLS.set(GIT_CALLS.get() + 1);
    subprocess_as(
        command(repo).args(args),
        stdin,
        10,
        16 * 1024 * 1024,
        Program::Git,
        role,
    )
}

fn checked(output: Output) -> Result<String> {
    ensure!(output.status.success(), "GIT");
    String::from_utf8(output.stdout).context("SCOPE")
}

pub fn git(repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<String> {
    checked(git_output(repo, args, stdin)?)
}

fn read(repo: &Path, args: &[&str]) -> Result<String> {
    checked(git_output_as(repo, args, None, Role::Read)?)
}

fn write(repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<String> {
    checked(git_output_as(repo, args, stdin, Role::Write)?)
}

pub fn fetch_candidate(dir: &Path, source: &Path, reference: &str) -> Result<()> {
    let (digest, attempt) = reference
        .strip_prefix("refs/swdf/candidates/")
        .and_then(|rest| rest.split_once('/'))
        .context("REF")?;
    ensure!(
        source.is_absolute()
            && source.is_dir()
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && matches!(attempt, "1" | "2" | "3"),
        "REF"
    );
    let mut fetch = command(dir);
    fetch
        .env("GIT_ALLOW_PROTOCOL", "file")
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=always",
            "fetch",
            "--no-tags",
            "--no-recurse-submodules",
            "--no-write-fetch-head",
            "--depth=2",
            "--",
        ])
        .arg(source)
        .arg(format!("{reference}:{reference}"));
    checked(subprocess_as(
        &mut fetch,
        None,
        10,
        16 * 1024 * 1024,
        Program::Git,
        Role::Fetch,
    )?)?;
    Ok(())
}

fn oid(hash: &str) -> bool {
    hash.len() == 40
        && hash
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn write_object(repo: &Path, args: &[&str], bytes: &[u8]) -> Result<String> {
    let hash = write(repo, args, Some(bytes))?.trim().to_owned();
    ensure!(oid(&hash), "REF");
    Ok(hash)
}

#[derive(Debug)]
struct Entry {
    mode: String,
    kind: String,
    hash: String,
}

fn entries(repo: &Path, commit: &str) -> Result<BTreeMap<String, Entry>> {
    ensure!(oid(commit), "REF");
    // Include tree nodes so that adding even an empty directory cannot evade the scope check.
    let listing = read(repo, &["ls-tree", "-rzt", "--full-tree", commit])?;
    let mut names = BTreeSet::new();
    let mut files = BTreeMap::new();
    for row in listing.split_terminator('\0') {
        let (info, file) = row.split_once('\t').context("SCOPE")?;
        let mut words = info.split(' ');
        let mode = words.next().context("SCOPE")?;
        let kind = words.next().context("SCOPE")?;
        let hash = words.next().context("SCOPE")?;
        ensure!(oid(hash) && words.next().is_none(), "SCOPE");
        ensure!(
            names.insert(file.nfc().collect::<String>().to_lowercase()),
            "SCOPE"
        );
        files.insert(
            file.to_owned(),
            Entry {
                mode: mode.into(),
                kind: kind.into(),
                hash: hash.into(),
            },
        );
    }
    Ok(files)
}

fn read_blob(repo: &Path, entry: &Entry) -> Result<String> {
    ensure!(
        entry.kind == "blob" && matches!(entry.mode.as_str(), "100644" | "100755"),
        "SCOPE"
    );
    let content = read(repo, &["cat-file", "blob", &entry.hash])?;
    ensure!(!content.contains('\0') && content.len() <= 65536, "SCOPE");
    Ok(content)
}

pub fn sources(repo: &Path, commit: &str, paths: &Value) -> Result<Value> {
    let files = entries(repo, commit)?;
    let mut bundle = json!({});
    for path in paths.as_array().context("SCOPE")? {
        let path = path.as_str().context("SCOPE")?;
        bundle[path] = Value::from(read_blob(repo, files.get(path).context("SCOPE")?)?);
    }
    Ok(bundle)
}

pub fn inspect(repo: &Path, order: &Value, head: &str, attempt: u64) -> Result<Value> {
    ensure!(oid(head), "REF");
    let commit = read(repo, &["cat-file", "commit", head])?;
    let (headers, _) = commit.split_once("\n\n").context("REF")?;
    let parents: Vec<_> = headers
        .lines()
        .filter_map(|row| row.strip_prefix("parent "))
        .collect();
    let check = call(
        "checkParent",
        &[order.clone(), json!({"head":head, "parents":parents})],
    )?;
    ensure!(check.is_null(), "PARENT");
    let tree = headers
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("tree "))
        .filter(|s| oid(s))
        .context("REF")?;
    let base = entries(repo, order["base"].as_str().context("REF")?)?;
    let proposed = entries(repo, head)?;
    ensure!(base.len() == proposed.len(), "SCOPE");
    let allowed = order["files"].as_array().context("SCOPE")?;
    let mut modified = Vec::new();
    for (file, before) in &base {
        let after = proposed.get(file).context("SCOPE")?;
        ensure!(
            before.mode == after.mode && before.kind == after.kind,
            "SCOPE"
        );
        if before.hash == after.hash || before.kind == "tree" {
            continue;
        }
        ensure!(allowed.iter().any(|name| name == file), "SCOPE");
        read_blob(repo, before)?;
        read_blob(repo, after)?;
        modified.push(file);
    }
    ensure!(!modified.is_empty(), "SCOPE");
    Ok(json!({"attempt":attempt, "head":head, "tree":tree, "parents":parents,"modified":modified}))
}

fn message(order: &Value, digest: &str, attempt: u64) -> Result<String> {
    let goal = order["goal"]
        .as_str()
        .context("ORDER")?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let repo = &order["repo"];
    let work = order["workId"].as_str().context("ORDER")?;
    Ok(format!(
        "{goal}\n\nSWDF-Key: {repo}/{work}\nSWDF-Digest: {digest}\nSWDF-Attempt: {attempt}\n"
    ))
}

fn candidate_ref(digest: &str, attempt: u64) -> String {
    format!("refs/swdf/candidates/{digest}/{attempt}")
}

pub fn recovered_head(
    repo: &Path,
    order: &Value,
    digest: &str,
    attempt: u64,
) -> Result<Option<String>> {
    let name = candidate_ref(digest, attempt);
    let listing = read(
        repo,
        &["for-each-ref", "--format=%(objectname) %(refname)", &name],
    )?;
    if listing.is_empty() {
        return Ok(None);
    }
    let (head, found) = listing.trim_end().split_once(' ').context("BINDING")?;
    ensure!(oid(head) && found == name, "BINDING");
    let commit = read(repo, &["cat-file", "commit", head])?;
    let (_, body) = commit.split_once("\n\n").context("BINDING")?;
    ensure!(body == message(order, digest, attempt)?, "BINDING");
    Ok(Some(head.to_owned()))
}

pub fn freeze(
    repo: &Path,
    order: &Value,
    digest: &str,
    attempt: u64,
    changes: &[Value],
) -> Result<Value> {
    let base = order["base"].as_str().context("REF")?;
    let files = entries(repo, base)?;
    let dir = tempfile::tempdir()?;
    let index = |args: &[&str]| -> Result<String> {
        let mut command = command(repo);
        command
            .args(args)
            .env("GIT_INDEX_FILE", dir.path().join("index"));
        checked(subprocess_as(
            &mut command,
            None,
            10,
            16 * 1024 * 1024,
            Program::Git,
            Role::Write,
        )?)
    };
    index(&["read-tree", base])?;
    let mut paths = BTreeSet::new();
    for change in changes {
        let file = change["file"].as_str().context("SCOPE")?;
        let content = change["content"].as_str().context("SCOPE")?;
        let original = files.get(file).context("SCOPE")?;
        ensure!(
            paths.insert(file)
                && order["files"]
                    .as_array()
                    .context("SCOPE")?
                    .contains(&change["file"])
                && read_blob(repo, original)? != content,
            "SCOPE"
        );
        let blob = write_object(repo, &["hash-object", "-w", "--stdin"], content.as_bytes())?;
        index(&["update-index", "--cacheinfo", &original.mode, &blob, file])?;
    }
    let tree = index(&["write-tree"])?;
    let head = write_object(
        repo,
        &["commit-tree", tree.trim(), "-p", base],
        message(order, digest, attempt)?.as_bytes(),
    )?;
    let candidate = inspect(repo, order, &head, attempt)?;
    write(
        repo,
        &["update-ref", &candidate_ref(digest, attempt), &head, ZERO],
        None,
    )?;
    Ok(candidate)
}

pub fn init_fixture(repo: &Path, base: &Value) -> Result<String> {
    fs::create_dir_all(repo)?;
    if repo.join(".git").is_dir() {
        let head = read(repo, &["rev-parse", "--verify", "refs/swdf/example/base"])?;
        let hash = head.trim();
        let paths = Value::Array(
            base.as_object()
                .context("SCOPE")?
                .keys()
                .cloned()
                .map(Value::from)
                .collect(),
        );
        ensure!(sources(repo, hash, &paths)? == *base, "BINDING");
        return Ok(hash.into());
    }
    ensure!(repo.read_dir()?.next().is_none(), "SCOPE");
    write(
        repo,
        &[
            "init",
            "--initial-branch=main",
            "--object-format=sha1",
            "--template=",
        ],
        None,
    )?;
    for (file, content) in base.as_object().context("SCOPE")? {
        let blob = write_object(
            repo,
            &["hash-object", "-w", "--stdin"],
            content.as_str().context("SCOPE")?.as_bytes(),
        )?;
        write(
            repo,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                "100644",
                &blob,
                file,
            ],
            None,
        )?;
    }
    let tree = write(repo, &["write-tree"], None)?;
    let hash = write_object(
        repo,
        &["commit-tree", tree.trim()],
        b"Allow paged navigation\n",
    )?;
    for name in ["refs/heads/main", "refs/swdf/example/base"] {
        write(repo, &["update-ref", name, &hash, ZERO], None)?;
    }
    write(repo, &["checkout-index", "-a"], None)?;
    Ok(hash)
}
