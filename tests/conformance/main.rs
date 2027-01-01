mod application;
mod certification;
mod discovery;
mod readiness;

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use swdf::{contract, pager};

fn example() -> Value {
    contract::parse(include_bytes!("../../verification/fixtures/example.json")).unwrap()
}

fn quint_set(ids: &[impl AsRef<str>]) -> String {
    let names = ids
        .iter()
        .map(|id| json!(id.as_ref()).to_string())
        .collect::<Vec<_>>();
    format!("Set({})", names.join(","))
}

fn check(models: &[&str], body: &str, count: usize) -> Result<tempfile::TempDir> {
    let dir = tempfile::tempdir()?;
    for model in models {
        fs::copy(
            model,
            dir.path().join(Path::new(model).file_name().unwrap()),
        )?;
    }
    fs::write(
        dir.path().join("Compare.qnt"),
        format!("module Compare {{\n{body}\n}}"),
    )?;
    let mut command = Command::new("quint");
    command.current_dir(dir.path()).args([
        "test",
        "Compare.qnt",
        "--backend=typescript",
        "--seed=42",
        "--match=^compare",
        "--out=result.json",
    ]);
    if models == ["verification/pager/Pager.qnt"] {
        command.arg("--out-itf={test}.json");
    }
    let output = command.output().context("Quint 0.35.1")?;
    let result: Value = serde_json::from_slice(
        &fs::read(dir.path().join("result.json"))
            .with_context(|| String::from_utf8_lossy(&output.stderr).into_owned())?,
    )?;
    ensure!(
        output.status.success()
            && count > 0
            && result["passed"]
                .as_array()
                .is_some_and(|tests| tests.len() == count)
            && ["errors", "failed", "ignored"]
                .iter()
                .all(|key| result[key].as_array().is_some_and(Vec::is_empty)),
        "{models:?}: expected {count} checks, passed {}, failed {}, errors {}\n{}",
        result["passed"].as_array().map_or(0, Vec::len),
        result["failed"],
        result["errors"],
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(dir)
}

#[test]
#[ignore = "requires Quint 0.35.1"]
fn pager_matches_quint_on_every_representative_pair() -> Result<()> {
    let values = pager::representatives()
        .iter()
        .map(|&n| {
            if n.is_nan() {
                "NaN".to_owned()
            } else {
                (4.0 * n).to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let dir = check(
        &["verification/pager/Pager.qnt"],
        &format!(
            r#"
        import Pager.* from "./Pager"
        pure val order = [{values}]
        var results: List[List[bool]]
        run comparePagerTest = all {{
            order.length() == 66, order.indices().map(i => order.nth(i)) == Values,
            results' = order.foldl([], (rows, p) => rows.append(
              order.foldl([], (row, n) => row.append(Expected.contains((p, n))))))
        }}
    "#
        ),
        1,
    )?;
    let trace: Value =
        serde_json::from_slice(&fs::read(dir.path().join("comparePagerTest.json"))?)?;
    let rows = trace["states"][0]["results"]
        .as_array()
        .context("Pager results")?;
    ensure!(rows.len() == 66);
    let mut expected = Vec::new();
    for row in rows {
        let cells = row.as_array().context("Pager row")?;
        ensure!(cells.len() == 66 && cells.iter().all(Value::is_boolean));
        expected.extend_from_slice(cells);
    }
    expected.extend([json!(true), json!(1), json!(3), json!(21)]);
    let report = pager::verify(&pager::good_expression())?;
    assert!(report.passed() && report.agrees(&expected));
    Ok(())
}
