use super::RustProfile;
use crate::{
    digest,
    runner::subprocess_as,
    watch::{Program, Role},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, env, fs, path::Path, process::Command};

fn instrument(source: &str, method: &str, index: usize) -> Result<String> {
    let site = format!(".{method}");
    ensure!(source.matches(&site).count() == 1, "PROFILE_SITE");
    let fallback = method
        .strip_prefix("unwrap_or_else(|| ")
        .or_else(|| method.strip_prefix("unwrap_or("))
        .and_then(|v| v.strip_suffix(')'))
        .context("PROFILE_METHOD")?;
    let parts = regex::Regex::new(r#"^&([a-zA-Z_]\w*)\["(\w+)"\]$"#)?
        .captures(fallback)
        .context("PROFILE_FALLBACK")?;
    let (_, [receiver, key]) = parts.extract();
    // A concrete &Value parameter would also admit custom receivers through Deref coercion.
    let counted = method.replace(
        fallback,
        &format!(
            r#"{{
            trait JsonReceiver {{}}
            impl JsonReceiver for ::serde_json::Value {{}}
            impl<T: JsonReceiver> JsonReceiver for &T {{}}
            impl<T: JsonReceiver> JsonReceiver for &mut T {{}}
            fn check_json<T: JsonReceiver>(_: &T) {{}}
            check_json(&{receiver});
            ::std::eprintln!("{index}:fallback");
            &{receiver}["{key}"]
        }}"#
        ),
    );
    let traced = format!(
        r#".inspect(|_| ::std::eprintln!("{index}:some")).or_else(|| {{ ::std::eprintln!("{index}:none"); None }}).{counted}"#
    );
    Ok(source.replacen(&site, &traced, 1))
}

fn instrumented_build(
    dir: &Path,
    sites: &[(&str, &str)],
    build: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let root = dir.canonicalize()?;
    let mut originals = BTreeMap::new();
    let result = (|| {
        for (index, &(file, method)) in sites.iter().enumerate() {
            let path = root.join(file);
            ensure!(
                file.starts_with("src/") && file.ends_with(".rs") && path.canonicalize()? == path,
                "PROFILE_PATH"
            );
            let source = fs::read_to_string(&path)?;
            let traced = instrument(&source, method, index)?;
            originals.entry(path.clone()).or_insert(source);
            fs::write(path, traced)?;
        }
        build()
    })();
    let mut restored = Ok(());
    for (path, source) in originals {
        restored = restored.and(fs::write(path, source));
    }
    restored.context("PROFILE_RESTORE")?;
    result
}

#[derive(Clone, Default)]
struct Counter {
    some: usize,
    none: usize,
    fallback: usize,
}

fn control(output: &[u8], fields: &[String]) -> Result<String> {
    if fields.is_empty() {
        ensure!(!output.is_empty(), "PROFILE_EMPTY_OUTPUT");
        return Ok(format!("{:x}", Sha256::digest(output)));
    }
    let report: Value = serde_json::from_slice(output)?;
    let selected = fields
        .iter()
        .map(|field| {
            report
                .pointer(field)
                .filter(|value| !value.is_null())
                .context("PROFILE_FIELD")
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(digest(&json!(selected)))
}

pub(super) fn measure(dir: &Path, profile: &RustProfile, sites: &[(&str, &str)]) -> Result<Value> {
    instrumented_build(dir, sites, || {
        super::cargo(
            dir,
            &[
                "build",
                "--locked",
                "-p",
                &profile.package,
                "--bin",
                &profile.binary,
            ],
        )
    })?;
    let binary = dir
        .parent()
        .context("WORKSPACE")?
        .join("build/debug")
        .join(&profile.binary)
        .canonicalize()?;
    let mut counts = vec![Counter::default(); sites.len()];
    let mut controls = Vec::new();
    for workload in &profile.workloads {
        let mut cmd = Command::new(&binary);
        cmd.current_dir(dir)
            .env_clear()
            .env("PATH", env::var_os("PATH").context("PATH")?)
            .args(&workload.args);
        let output = subprocess_as(
            &mut cmd,
            workload.stdin.as_deref().map(str::as_bytes),
            120,
            16 * 1024 * 1024,
            Program::Target,
            Role::Execute,
        )?;
        ensure!(output.status.success(), "PROFILE_WORKLOAD");
        controls.push(control(&output.stdout, &workload.fields)?);
        for line in std::str::from_utf8(&output.stderr)?.lines() {
            let (id, kind) = line.split_once(':').context("PROFILE_TRACE")?;
            let count = counts
                .get_mut(id.parse::<usize>()?)
                .context("PROFILE_INDEX")?;
            match kind {
                "some" => count.some += 1,
                "none" => count.none += 1,
                "fallback" => count.fallback += 1,
                _ => bail!("PROFILE_TRACE"),
            }
        }
    }
    let mut counters = Vec::new();
    for ((_, method), c) in sites.iter().zip(counts) {
        let eager = method.starts_with("unwrap_or(");
        ensure!(
            c.fallback == c.none + if eager { c.some } else { 0 },
            "PROFILE_COUNTS"
        );
        counters.push(json!({"some":c.some,"fallback":c.fallback}));
    }
    Ok(json!({"counters":counters,"controls":controls}))
}

#[test]
fn separate_sites_are_counted_and_restored_even_if_the_build_fails() -> Result<()> {
    let temp = tempfile::tempdir()?;
    fs::create_dir(temp.path().join("src"))?;
    let file = "src/example.rs";
    let path = temp.path().join(file);
    let eager = r#"unwrap_or(&p["a"])"#;
    let lazy = r#"unwrap_or_else(|| &p["b"])"#;
    let source = format!("a.{eager}; b.{lazy};");
    fs::write(&path, &source)?;
    let result = instrumented_build(temp.path(), &[(file, eager), (file, lazy)], || {
        let text = fs::read_to_string(&path)?;
        let (a, b) = text.split_once("; b.").context("SITES")?;
        assert!(a.contains("0:some") && a.contains("0:fallback") && a.contains("unwrap_or({"));
        assert_eq!(a.matches(r#"p["a"]"#).count(), 1);
        assert!(
            b.contains("1:none") && b.contains("1:fallback") && b.contains("unwrap_or_else(|| {")
        );
        assert_eq!(b.matches(r#"p["b"]"#).count(), 1);
        bail!("BUILD_FAILED")
    });
    assert_eq!(result.unwrap_err().to_string(), "BUILD_FAILED");
    assert_eq!(fs::read_to_string(path)?, source);
    Ok(())
}

#[test]
fn workload_compares_required_json_values_or_every_output_byte() -> Result<()> {
    let fields = ["/items/0/a~1b".to_owned(), "/ok".to_owned()];
    let first = control(br#"{"items":[{"a/b":0}],"ok":false,"time":1}"#, &fields)?;
    assert_eq!(
        first,
        control(br#"{"time":2,"ok":false,"items":[{"a/b":0}]}"#, &fields)?
    );
    assert_ne!(
        first,
        control(br#"{"items":[{"a/b":1}],"ok":false}"#, &fields)?
    );
    assert!(control(br#"{"items":[{"a/b":0}],"ok":null}"#, &fields).is_err());
    assert!(control(br#"{"items":[],"ok":false}"#, &fields).is_err());
    assert!(control(b"plain text", &fields).is_err());
    assert!(control(b"", &[]).is_err());
    assert_ne!(control(b"\xff", &[])?, control(b"\xff\n", &[])?);
    Ok(())
}
