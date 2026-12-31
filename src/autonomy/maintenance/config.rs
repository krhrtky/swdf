use anyhow::{Result, ensure};
use regex::Regex;
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::Path};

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
    pub github: Target,
}

impl RustProfile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let profile: Self = serde_json::from_slice(bytes)?;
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
                && Regex::new(r"^[a-zA-Z0-9_-][a-zA-Z0-9_./-]*$")?.is_match(&t.branch)
                && t.branch.split('/').all(|part| !part.is_empty()
                    && !part.starts_with('.')
                    && !part.ends_with('.')
                    && !part.ends_with(".lock")
                    && !part.contains(".."))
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
    for (path, invalid) in [
        ("/files/0", "src/../build.rs"),
        ("/files/0", "src/tests.rs"),
        ("/binary", "../target"),
        ("/package", "--workspace"),
        ("/github/repo", "host/other/repo"),
        ("/github/branch", "main:other"),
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
