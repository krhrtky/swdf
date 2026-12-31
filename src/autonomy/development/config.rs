#[cfg(feature = "typescript")]
use anyhow::Context;
use anyhow::{Result, ensure};
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::Path};

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Profile {
    Rust(Box<RustProfile>),
    TypeScript(TypeScript),
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase", deny_unknown_fields)]
enum TypeScript {
    Local {},
    Delegated { delegation: String },
}

fn profile(bytes: &[u8]) -> Result<Profile> {
    let value: Value = serde_json::from_slice(bytes)?;
    ensure!(value.is_object(), "PROFILE");
    if value.get("kind").is_none() {
        return Ok(Profile::Rust(serde_json::from_slice(bytes)?));
    }
    Ok(serde_json::from_slice(bytes)?)
}

pub(super) fn route(
    host: Option<&super::Worker>,
    path: &Path,
    approved: Option<&str>,
) -> Result<Value> {
    let bytes = fs::read(path)?;
    match profile(&bytes)? {
        Profile::Rust(config) => {
            ensure!(host.is_none(), "HOST_PROFILE");
            let head = super::revision(&std::env::current_dir()?, "HEAD")?;
            super::Worker::develop(
                approved.unwrap_or(&head),
                &bytes,
                &config.validate()?,
                approved.is_some(),
            )
        }
        Profile::TypeScript(mode) => {
            ensure!(approved.is_none(), "APPLY_NOT_ALLOWED");
            #[cfg(not(feature = "typescript"))]
            {
                if let TypeScript::Delegated { delegation } = mode {
                    ensure!(
                        Regex::new(r"^[0-9a-f]{64}$")?.is_match(&delegation),
                        "DELEGATION_DIGEST"
                    );
                }
                anyhow::bail!("TYPESCRIPT_DISABLED")
            }
            #[cfg(feature = "typescript")]
            match mode {
                TypeScript::Local {} => {
                    ensure!(host.is_none(), "HOST_PROFILE");
                    super::super::run_local()
                }
                TypeScript::Delegated { delegation } => {
                    ensure!(
                        Regex::new(r"^[0-9a-f]{64}$")?.is_match(&delegation),
                        "DELEGATION_DIGEST"
                    );
                    host.context("HOST_REQUIRED")?
                        .tick_scoped(true, Some(&delegation))
                }
            }
        }
    }
}

impl super::Worker {
    pub fn tick_profile(&self, path: &Path) -> Result<Value> {
        route(Some(self), path, None)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub repo: String,
    pub id: u64,
    pub branch: String,
    pub workflow: u64,
    pub path: String,
    pub job: String,
}

impl Target {
    pub fn remote(&self) -> String {
        format!("https://github.com/{}.git", self.repo)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Workload {
    pub args: Vec<String>,
    pub fields: Vec<String>,
    #[serde(default)]
    pub stdin: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RustProfile {
    pub package: String,
    pub binary: String,
    pub files: Vec<String>,
    pub workloads: Vec<Workload>,
    #[serde(default)]
    pub lazy_json_lookups: bool,
    #[serde(default)]
    pub goals: Vec<super::acceptance::Goal>,
    pub github: Target,
}

impl RustProfile {
    #[cfg(test)]
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let Profile::Rust(profile) = profile(bytes)? else {
            anyhow::bail!("RUST_PROFILE");
        };
        profile.validate()
    }

    fn validate(self) -> Result<Self> {
        let profile = self;
        let t = &profile.github;
        let name = Regex::new(r"^[a-zA-Z0-9_][a-zA-Z0-9_-]*$")?;
        ensure!(
            name.is_match(&profile.package) && name.is_match(&profile.binary),
            "PACKAGE"
        );
        ensure!(
            Regex::new(r"^[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9_][A-Za-z0-9_.-]*$")?
                .is_match(&t.repo)
                && t.id > 0
                && t.workflow > 0
                && Regex::new(r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$")?.is_match(&t.branch)
                && t.branch != "HEAD"
                && Regex::new(r"^\.github/workflows/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*\.ya?ml$")?
                    .is_match(&t.path)
                && !t.job.trim().is_empty(),
            "GITHUB_PROFILE"
        );
        let path = Regex::new(r"^src/([a-zA-Z0-9_-]+/)*[a-zA-Z0-9_-]+\.rs$")?;
        ensure!(
            !profile.files.is_empty()
                && profile.files.iter().collect::<BTreeSet<_>>().len() == profile.files.len()
                && profile.files.iter().all(|file| path.is_match(file)
                    && !file.contains("/tests/")
                    && !file.ends_with("/tests.rs")
                    && !file.ends_with("_tests.rs")),
            "FILES"
        );
        ensure!(
            (1..=16).contains(&profile.workloads.len())
                && profile
                    .workloads
                    .iter()
                    .all(|w| w.fields.iter().all(|f| f.starts_with('/'))
                        && w.args.iter().all(|a| !a.contains('\0'))),
            "WORKLOADS"
        );
        super::acceptance::validate(&profile)?;
        Ok(profile)
    }

    pub fn check_files(&self, dir: &Path) -> Result<()> {
        let root = dir.canonicalize()?;
        for file in &self.files {
            let path = root.join(file);
            ensure!(
                fs::symlink_metadata(&path)?.is_file() && path.canonicalize()? == path,
                "SOURCE_PATH"
            );
        }
        Ok(())
    }
}

#[test]
fn profiles_pin_the_source_tree_and_github_target_before_execution() -> Result<()> {
    let example = include_bytes!("../../../examples/rust/swdf.json");
    RustProfile::parse(example)?;
    let mut legacy: Value = serde_json::from_slice(example)?;
    legacy.as_object_mut().unwrap().remove("kind");
    RustProfile::parse(&serde_json::to_vec(&legacy)?)?;
    for (path, invalid) in [
        ("/kind", "other"),
        ("/files/0", "src/../build.rs"),
        ("/files/0", "src/tests.rs"),
        ("/binary", "../target"),
        ("/package", "--workspace"),
        ("/github/repo", "host/other/repo"),
        ("/github/branch", "main:other"),
        ("/github/branch", "HEAD"),
        ("/github/branch", "next/release"),
        ("/github/path", "../workflow.yml"),
        ("/workloads/0/fields/0", "not-a-pointer"),
    ] {
        let mut v: serde_json::Value = serde_json::from_slice(example)?;
        *v.pointer_mut(path).unwrap() = invalid.into();
        assert!(
            RustProfile::parse(&serde_json::to_vec(&v)?).is_err(),
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn profiles_reject_mixed_modes_and_invalid_delegation_ids() -> Result<()> {
    use serde_json::json;

    for invalid in [
        json!({"mode":"local"}),
        json!({"kind":"typescript"}),
        json!({"kind":"typescript","mode":"unknown"}),
        json!({"kind":"typescript","mode":"local","delegation":null}),
        json!({"kind":"typescript","mode":"local","package":"swdf"}),
        json!({"kind":"typescript","mode":"delegated"}),
        json!({"kind":"typescript","mode":"delegated","delegation":"a".repeat(64),"extra":1}),
    ] {
        assert!(
            profile(&serde_json::to_vec(&invalid)?).is_err(),
            "{invalid}"
        );
    }
    let mut mixed: Value =
        serde_json::from_slice(include_bytes!("../../../examples/rust/swdf.json"))?;
    mixed["mode"] = "local".into();
    assert!(profile(&serde_json::to_vec(&mixed)?).is_err());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("worker.json");
    for id in ["a".repeat(63), "x".repeat(64), "a".repeat(65)] {
        let config = json!({"kind":"typescript","mode":"delegated","delegation":id});
        fs::write(&path, serde_json::to_vec(&config)?)?;
        assert_eq!(
            route(None, &path, None).unwrap_err().to_string(),
            "DELEGATION_DIGEST"
        );
    }
    Ok(())
}
