use super::{Object, digest, object, runner, text};
use crate::watch::{Program, Role};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

const VERSION: &str = "Version 5.9.3";
const COMMON: &[&str] = &[
    "--strict",
    "--target",
    "es2022",
    "--module",
    "es2022",
    "--lib",
    "es2022",
    "--noResolve",
    "--typeRoots",
    "empty",
    "--pretty",
    "false",
];
const STEPS: [(&str, &[&str]); 3] = [
    ("type", &["--noEmit"]),
    (
        "lint",
        &[
            "--noEmit",
            "--noUnusedLocals",
            "--noUnusedParameters",
            "--noImplicitReturns",
            "--noFallthroughCasesInSwitch",
            "--allowUnreachableCode",
            "false",
        ],
    ),
    ("build", &["--noEmitOnError", "--outDir", "build"]),
];

fn commands(count: usize) -> impl Iterator<Item = (&'static str, Vec<String>)> {
    STEPS.into_iter().map(move |(name, flags)| {
        let args = COMMON
            .iter()
            .chain(flags)
            .map(|s| (*s).to_owned())
            .chain((0..count).map(|i| format!("module{i}.ts")))
            .collect();
        (name, args)
    })
}

pub fn run(sources: &Value) -> Result<Value> {
    let exe = std::env::current_exe()?;
    compile(sources, exe.parent().context("STATIC")?)
}

fn compile(sources: &Value, tools: &Path) -> Result<Value> {
    let files = object(sources)?;
    ensure!(!files.is_empty(), "STATIC");
    let work = tempfile::tempdir()?;
    fs::create_dir(work.path().join("empty"))?;
    let mut inputs = json!({});
    for (i, (file, source)) in files.iter().enumerate() {
        let content = text(source).context("STATIC")?;
        ensure!(
            content.len() <= 65536
                && !content.contains("///")
                && !content.to_ascii_lowercase().contains("@ts-"),
            "STATIC"
        );
        fs::write(work.path().join(format!("module{i}.ts")), content)?;
        inputs[file] = digest(source).into();
    }
    let invoke = |args: &[String]| {
        runner::subprocess_as(
            Command::new(tools.join("node"))
                .arg(tools.join("tsc"))
                .args(args)
                .current_dir(work.path())
                .env_clear(),
            None,
            30,
            1024 * 1024,
            Program::Node,
            Role::Verify,
        )
    };
    let version = invoke(&["--version".into()])?;
    let compiler = std::str::from_utf8(&version.stdout)?.trim();
    ensure!(
        version.status.success() && version.stderr.is_empty() && compiler == VERSION,
        "STATIC"
    );
    let mut steps = json!({});
    for (name, args) in commands(files.len()) {
        let output = invoke(&args)?;
        ensure!(
            output.status.success() && output.stdout.is_empty() && output.stderr.is_empty(),
            "STATIC"
        );
        steps[name] = json!({"args":args,"exit":output.status.code()});
    }
    let mut outputs = json!({});
    for (i, file) in files.keys().enumerate() {
        let js = fs::read_to_string(work.path().join(format!("build/module{i}.js")))
            .context("STATIC")?;
        ensure!(!js.trim().is_empty(), "STATIC");
        outputs[file] = digest(&Value::String(js)).into();
    }
    Ok(json!({"compiler":compiler,"inputs":inputs,"steps":steps,"outputs":outputs}))
}

pub(super) fn isolated(profile: &Value, sources: &Value) -> Result<Value> {
    let Some(image) = profile.get("staticImage") else {
        return Ok(Value::Null);
    };
    let mut receipt = runner::sandbox(
        image.as_str().context("IMAGE")?,
        &profile["limits"],
        "swdf",
        &["static-check"],
        &serde_json::to_vec(sources)?,
        None,
    )?;
    let hashes: Object = object(sources)?
        .iter()
        .map(|(k, v)| (k.clone(), digest(v).into()))
        .collect();
    ensure!(matches_run(&hashes, &receipt), "STATIC");
    receipt["image"] = image.clone();
    Ok(receipt)
}

fn matches_run(inputs: &Object, receipt: &Value) -> bool {
    let (Some(outputs), Some(steps)) =
        (receipt["outputs"].as_object(), receipt["steps"].as_object())
    else {
        return false;
    };
    let checksum = |value: &Value| {
        value.as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
    };
    !inputs.is_empty()
        && receipt["compiler"] == VERSION
        && receipt["inputs"].as_object() == Some(inputs)
        && outputs.keys().eq(inputs.keys())
        && outputs.values().chain(inputs.values()).all(checksum)
        && steps.len() == STEPS.len()
        && commands(inputs.len())
            .all(|(name, args)| steps.get(name) == Some(&json!({"args":args, "exit":0})))
}

pub(crate) fn valid(profile: &Value, source: &Value, receipt: &Value) -> bool {
    let Some(image) = profile.get("staticImage") else {
        return receipt.is_null();
    };
    if receipt["image"] != *image || !image.as_str().is_some_and(|s| runner::IMAGE.is_match(s)) {
        return false;
    }
    if let Some(modules) = profile["modules"].as_object() {
        return source.as_object().is_some_and(|inputs| {
            inputs.keys().eq(modules.keys()) && matches_run(inputs, receipt)
        });
    }
    let Some(file) = profile["file"].as_str() else {
        return false;
    };
    matches_run(&Object::from_iter([(file.into(), source.clone())]), receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r04_checks_every_stage_and_emitted_module_against_the_registered_toolchain() -> Result<()> {
        let profile = json!({"staticImage": format!("checker@sha256:{}", "a".repeat(64)),
            "modules":{"src/a.ts":{},"src/b.ts":{}}});
        let sources = json!({"src/a.ts":"export const a: number = 1;", "src/b.ts":"export const b: number = 2;"});
        let missing = tempfile::tempdir()?;
        assert!(compile(&sources, missing.path()).is_err());
        let inputs = json!({"src/a.ts":digest(&sources["src/a.ts"]),"src/b.ts":digest(&sources["src/b.ts"])});
        let mut record = json!({"compiler":VERSION,"image":profile["staticImage"], "inputs":inputs,
            "outputs":{"src/a.ts":digest(&json!("export const a = 1;")),
                       "src/b.ts":digest(&json!("export const b = 2;"))}});
        for (stage, args) in commands(2) {
            record["steps"][stage] = json!({"args":args,"exit":0});
        }
        assert!(valid(&profile, &inputs, &record));
        for (pointer, value) in [
            ("/image", json!("checker:latest")),
            ("/compiler", json!("Version 5.8.0")),
            ("/inputs/src~1a.ts", inputs["src/b.ts"].clone()),
            ("/outputs/src~1b.ts", Value::Null),
            ("/steps/type/args", json!(["--noCheck"])),
            ("/steps/lint", Value::Null),
            ("/steps/build/exit", json!(1)),
        ] {
            let mut changed = record.clone();
            *changed.pointer_mut(pointer).unwrap() = value;
            assert!(!valid(&profile, &inputs, &changed), "{pointer}");
        }
        Ok(())
    }
}
