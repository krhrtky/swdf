use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use swdf::quint as rust;

pub(super) fn check(sources: &[PathBuf]) -> Result<BTreeMap<PathBuf, BTreeSet<String>>> {
    let mut properties = BTreeMap::new();
    for source in sources {
        let names = check_file(source).with_context(|| source.display().to_string())?;
        if let Some(names) = names {
            properties.insert(source.clone(), names);
        }
    }
    Ok(properties)
}

fn items(array: &Value) -> &[Value] {
    array.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn declarations_match<S: rust::Machine>(typed: &Value, entry: &str) -> Result<()> {
    let mut fields = Vec::new();
    let mut actions = Vec::new();
    for module in items(&typed["modules"]) {
        let name = module["name"].as_str().context("module name")?;
        if name.starts_with("MC") && name != entry {
            continue;
        }
        for d in items(&module["declarations"]) {
            if d["kind"] == "var" {
                fields.push(d["name"].as_str().context("variable name")?);
            } else if d["qualifier"] == "action" {
                actions.push(d["name"].as_str().context("action name")?);
            }
        }
    }
    for (kind, mut expected, actual) in [
        ("var", fields, S::VARIABLES),
        ("action", actions, S::ACTIONS),
    ] {
        expected.sort_unstable();
        let mut actual = actual.to_vec();
        actual.sort_unstable();
        ensure!(
            expected == actual && !actual.windows(2).any(|w| w[0] == w[1]),
            "{entry} {kind} Quint={expected:?} Rust={actual:?}"
        );
    }
    Ok(())
}

fn check_file(source: &Path) -> Result<Option<BTreeSet<String>>> {
    let work = tempfile::tempdir()?;
    let name = source
        .file_stem()
        .and_then(|s| s.to_str())
        .context("module name")?;
    let input = source.canonicalize()?;
    let run = |args: &[&str]| -> Result<Value> {
        let output = work.path().join(format!("{}.json", args[0]));
        let result = Command::new("quint")
            .current_dir(work.path())
            .args(args)
            .arg(&input)
            .arg("--out")
            .arg(&output)
            .output()
            .context("quint 0.35.1")?;
        if !result.status.success() && !result.stderr.is_empty() {
            anyhow::bail!("quint: {}", String::from_utf8_lossy(&result.stderr));
        }
        let ast: Value = serde_json::from_slice(&fs::read(output)?)?;
        ensure!(
            result.status.success(),
            "quint {}: {}",
            args[0],
            ast["errors"]
        );
        Ok(ast)
    };

    // The type checker includes imported modules but only the parser emits source locations.
    let parsed = run(&["parse", "--source-map", "locations.json"])?;
    let locations: Value = serde_json::from_slice(&fs::read(work.path().join("locations.json"))?)?;
    let local: BTreeSet<_> = items(&parsed["modules"])
        .iter()
        .filter(|m| locations["map"][m["id"].to_string()][0] == 0)
        .filter_map(|m| m["name"].as_str())
        .collect();
    ensure!(local.contains(name), "module {name} がありません");
    let typed = run(&["typecheck"])?;
    let declarations: Vec<_> = items(&typed["modules"])
        .iter()
        .filter(|m| m["name"].as_str().is_some_and(|n| local.contains(n)))
        .flat_map(|m| items(&m["declarations"]))
        .collect();
    let imports = |module: &str, file: &str| {
        declarations
            .iter()
            .any(|d| d["kind"] == "import" && d["protoName"] == module && d["fromSource"] == file)
    };
    if name == "Application" {
        ensure!(
            imports("Dispatch", "./Dispatch") && imports("Release", "./Release"),
            "受付と公開の操作を共有してください"
        );
    }
    match name {
        "Admission" => declarations_match::<rust::admission::State>(&typed, name)?,
        "Readiness" => declarations_match::<rust::readiness::State>(&typed, name)?,
        "MCDispatch" => declarations_match::<rust::dispatch::State>(&typed, name)?,
        "MCRelease" => declarations_match::<rust::release::State>(&typed, name)?,
        "Application" => declarations_match::<rust::application::State>(&typed, name)?,
        "Autonomy" => declarations_match::<rust::autonomy::State>(&typed, name)?,
        "Campaign" => declarations_match::<rust::campaign::State>(&typed, name)?,
        "Factory" => {
            declarations_match::<rust::factory::State>(&typed, name)?;
            declarations_match::<rust::factory_spots::State>(&typed, name)?;
        }
        "Certification" => declarations_match::<rust::certification::State>(&typed, name)?,
        "IssueWait" => declarations_match::<rust::issue_wait::State>(&typed, name)?,
        "Transactions" => declarations_match::<rust::transactions::State>(&typed, name)?,
        _ => {}
    }
    let Some(target) = name.strip_prefix("MC") else {
        if name == "Replay" {
            check_restriction(&declarations, "ReplayNext")?;
            declarations_match::<rust::replay::State>(&typed, name)?;
        } else if source.with_file_name(format!("MC{name}.qnt")).is_file() {
            ensure!(
                declarations.iter().all(|d| d["qualifier"] != "temporal"),
                "temporal は MC 側に定義してください"
            );
        }
        return Ok(None);
    };

    ensure!(
        imports(target, &format!("./{target}")),
        "{target} の import がありません"
    );
    if name == "MCApplication" {
        ensure!(
            imports("ReleaseSpec", "./MCRelease"),
            "ReleaseSpec を共有してください"
        );
    }
    if name == "MCRelease" {
        ensure!(
            imports("DispatchSpec", "./MCDispatch"),
            "DispatchSpec を共有してください"
        );
        check_restriction(&declarations, "Follow")?;
        for (cut, scenario) in ["Direct", "AfterRef", "AfterPR", "AfterStatus", "AfterMerge"]
            .iter()
            .enumerate()
        {
            ensure!(
                declarations.iter().any(|d| d["name"] == *scenario
                    && d["expr"]["opcode"] == "Follow"
                    && d["expr"]["args"][0]["value"] == cut),
                "{scenario} は Follow({cut}) を使ってください"
            );
        }
    }
    let mut properties = BTreeSet::new();
    for d in declarations {
        let id = d["name"].as_str().unwrap_or_default();
        ensure!(
            d["kind"] != "var",
            "var {id} は {target} に定義してください"
        );
        if d["qualifier"] == "action" {
            ensure!(
                matches!(id, "init" | "step") && d["expr"]["kind"] == "name",
                "action {id} は {target} に定義してください"
            );
        }
        if matches!(d["qualifier"].as_str(), Some("val" | "temporal"))
            && typed["types"][d["id"].to_string()]["type"]["kind"] == "bool"
        {
            properties.insert(id.to_owned());
        }
    }
    Ok(Some(properties))
}

fn check_restriction(declarations: &[&Value], name: &str) -> Result<()> {
    let def = declarations
        .iter()
        .find(|d| d["name"] == name && d["qualifier"] == "temporal")
        .with_context(|| format!("temporal {name} がありません"))?;
    let expr = &def["expr"];
    let body = if expr["kind"] == "lambda" {
        &expr["expr"]
    } else {
        expr
    };
    let terms = items(&body["args"]);
    ensure!(
        matches!(body["opcode"].as_str(), Some("actionAll" | "and"))
            && terms.len() > 1
            && terms.iter().any(|t| t["name"] == "step"),
        "{name} は step との論理積にしてください"
    );
    if name == "ReplayNext" {
        ensure!(
            terms.iter().any(matches_trace),
            "ReplayNext で next(Visible) と Trace を照合してください"
        );
    }
    Ok(())
}

fn matches_trace(expr: &Value) -> bool {
    let sides = items(&expr["args"]);
    let next = |v: &Value, name: &str| v["opcode"] == "next" && v["args"][0]["name"] == name;
    expr["opcode"] == "eq"
        && sides.len() == 2
        && [0, 1].into_iter().any(|i| {
            let trace = &sides[1 - i];
            let index = &trace["args"][1];
            next(&sides[i], "Visible")
                && trace["opcode"] == "nth"
                && trace["args"][0]["name"] == "Trace"
                && index["opcode"] == "isub"
                && next(&index["args"][0], "i")
                && index["args"][1]["value"] == 1
        })
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn rejects_replay_bypassing_step_or_comparing_the_previous_state() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Replay.qnt");
    fs::copy(
        "domain/application/Dispatch.qnt",
        dir.path().join("Dispatch.qnt"),
    )?;
    for condition in [
        "all { step or true, next(Visible) == Trace.nth(next(i) - 1) }",
        "all { step, Visible == Trace.nth(next(i) - 1) }",
        "all { step, next(Visible) == Trace.nth(next(i) - 2) }",
    ] {
        fs::write(
            &path,
            format!(
                r#"module Replay {{
  import Dispatch.* from "./Dispatch"
  const Trace: List[(str, int, int)]
  var i: int
  action step = all {{ DispatchNext, i' = i + 1 }}
  temporal ReplayNext = {condition}
}}"#
            ),
        )?;
        let err = check(std::slice::from_ref(&path)).unwrap_err();
        assert!(
            err.root_cause().to_string().contains("ReplayNext"),
            "{err:#}"
        );
    }
    Ok(())
}
