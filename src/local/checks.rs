pub mod api;

use crate::contract::{hash, valid_answer};
use crate::pager::{self, PREFIX, SUFFIX};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    process::{Command, Stdio},
};

pub const ORIGINAL: &str = "p <= n";
pub const BAD: &str = "p <= n && !(p === 2 && n === 2)";
pub fn source(expr: &str) -> String {
    format!("{PREFIX}{expr}{SUFFIX}")
}

pub fn answer(expr: &str) -> Value {
    json!({"changes":[{"file":"src/pager.ts","content":source(expr)}],
       "criteria":[{"id":"AC-1","implementation":"最終位置の判定を修正","validation":"最終ページを独立検証する"},
                   {"id":"AC-2","implementation":"途中の移動を維持","validation":"途中のページを独立検証する"}],
       "unresolved":[]})
}

fn answer_content<'a>(answer: &'a Value, file: &str) -> Result<&'a str> {
    ensure!(valid_answer(answer), "INVALID_ANSWER");
    ensure!(answer["unresolved"] == json!([]), "UNRESOLVED");
    let ids: Vec<_> = answer["criteria"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    ensure!(
        ids == ["AC-1", "AC-2"] || ids == ["AC-2", "AC-1"],
        "CRITERIA"
    );
    let changes = answer["changes"].as_array().unwrap();
    ensure!(changes.len() == 1 && changes[0]["file"] == file, "SCOPE");
    let content = changes[0]["content"].as_str().context("CONTENT")?;
    ensure!(content.len() <= 65536, "OUTPUT_LIMIT");
    Ok(content)
}

pub fn expression(answer: &Value) -> Result<&str> {
    let content = answer_content(answer, "src/pager.ts")?;
    let expr = content
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(SUFFIX))
        .context("FIXED_SOURCE")?;
    ensure!(expr != ORIGINAL, "EMPTY_CHANGE");
    Ok(expr)
}

fn valid(p: f64, n: f64) -> bool {
    p.fract() == 0. && n.fract() == 0. && 1. <= p && p <= n && n <= 21.
}

fn case(p: usize, n: usize) -> (&'static str, String) {
    match (p, n) {
        (2, 2) => ("public-AC-1", "last-two".into()),
        (1, 2) => ("public-AC-2", "first-of-two".into()),
        (1, 1) => ("private-AC-1", "single".into()),
        (20, 20) => ("private-AC-1", "last-twenty".into()),
        (21, 21) => ("private-AC-1", "last-twenty-one".into()),
        (19, 20) => ("private-AC-2", "penultimate".into()),
        (4, 10) => ("private-AC-2", "middle".into()),
        _ => (
            if p == n {
                "private-AC-1"
            } else {
                "private-AC-2"
            },
            format!("page-{p}-{n}"),
        ),
    }
}

pub fn suites(plan: &Value) -> Result<Value> {
    let mut tests = BTreeMap::<&str, Vec<String>>::new();
    for n in 1..=21 {
        for p in 1..=n {
            let (suite, id) = case(p, n);
            tests.entry(suite).or_default().push(id);
        }
    }
    let mut regression = vec!["first-page".into(), "prev".into(), "out-of-range".into()];
    let points = pager::representatives();
    for (i, &p) in points.iter().enumerate() {
        for (j, &n) in points.iter().enumerate() {
            if !valid(p, n) && (p, n) != (3., 2.) {
                regression.push(format!("outside-{i}-{j}"));
            }
        }
    }
    tests.insert("regression", regression);
    tests.insert(
        "static",
        [
            "return-type",
            "expression-limits",
            "fixed-source",
            "node-exit",
        ]
        .map(String::from)
        .to_vec(),
    );
    tests.insert(
        "runtime",
        ["last-disabled", "forward-enabled"]
            .map(String::from)
            .to_vec(),
    );
    tests.insert(
        "control",
        ["red-before", "good-reference", "bad-boundary", "always-off"]
            .map(String::from)
            .to_vec(),
    );
    ensure!(
        plan["counts"].as_object().context("COUNTS")?.len() == tests.len(),
        "PLAN"
    );
    for (id, cases) in &tests {
        ensure!(
            plan["counts"][id] == cases.len()
                && cases.iter().collect::<BTreeSet<_>>().len() == cases.len(),
            "PLAN {id}"
        );
    }
    Ok(json!(tests))
}

#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Measurements {
    pub failures: BTreeSet<String>,
    pub values: Vec<Value>,
    #[serde(skip)]
    ran: Runs,
    source: String,
    exit: i32,
}

fn node_grid(source: &str, method: &str, extra_calls: &str) -> Result<(Vec<Value>, i32)> {
    let points = pager::representatives();
    let literals = points
        .iter()
        .map(|x| x.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let harness = format!(
        r#"
((evaluate) => {{
  const points = [{literals}];
  const grid = points.flatMap((p,i) => points.map((n,j) => [i,j,evaluate(p,n)]));
  globalThis.console.log(globalThis.JSON.stringify([grid,[{extra_calls}]]));
}})({method});
"#
    );
    let mut child = Command::new("node")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").context("PATH")?)
        .args(["--input-type=module-typescript", "--no-warnings"])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("{source}{harness}").as_bytes())?;
    let out = child.wait_with_output()?;
    ensure!(out.status.success(), "RUNTIME_ERROR");
    let (grid, extra): (Vec<(usize, usize, Value)>, Vec<Value>) =
        serde_json::from_slice(&out.stdout)?;
    ensure!(grid.len() == points.len() * points.len(), "INCOMPLETE_GRID");
    let mut values = Vec::with_capacity(grid.len() + extra.len());
    for (index, (i, j, value)) in grid.into_iter().enumerate() {
        ensure!(
            (i, j) == (index / points.len(), index % points.len()),
            "INPUT_MISMATCH"
        );
        values.push(value);
    }
    values.extend(extra);
    Ok((values, out.status.code().context("NODE_EXIT")?))
}

fn measure(source: &str) -> Result<Measurements> {
    let (values, exit) = node_grid(
        source,
        "canNext",
        "evaluate(1,3),prev(2),next(3,3),next(20,21)",
    )?;
    let (failures, ran) = inspect(&values)?;
    Ok(Measurements {
        values,
        failures,
        ran,
        source: source.to_owned(),
        exit,
    })
}

type Runs = BTreeMap<&'static str, Vec<String>>;

fn inspect(values: &[Value]) -> Result<(BTreeSet<String>, Runs)> {
    let points = pager::representatives();
    let end = points.len() * points.len();
    ensure!(values.len() == end + 4 && end == 4356, "INCOMPLETE");
    let mut ran = Runs::new();
    let mut failures = BTreeSet::new();
    let mut record = |suite: &'static str, id: String, passed: bool| {
        if !passed {
            failures.insert(format!("{suite}/{id}"));
        }
        ran.entry(suite).or_default().push(id);
    };
    for (i, &p) in points.iter().enumerate() {
        for (j, &n) in points.iter().enumerate() {
            let actual = values[i * points.len() + j]
                .as_bool()
                .context("RESULT_TYPE")?;
            if valid(p, n) {
                let path = 1..=n as usize;
                let (suite, id) = case(p as usize, n as usize);
                record(suite, id, actual == path.contains(&(p as usize + 1)));
            } else {
                let id = if (p, n) == (3., 2.) {
                    "out-of-range".to_owned()
                } else {
                    format!("outside-{i}-{j}")
                };
                record("regression", id, actual == (p >= 1. && p <= n));
            }
        }
    }
    for (index, (suite, id, expected)) in [
        ("regression", "first-page", json!(true)),
        ("regression", "prev", json!(1)),
        ("runtime", "last-disabled", json!(3)),
        ("runtime", "forward-enabled", json!(21)),
    ]
    .into_iter()
    .enumerate()
    {
        let actual = &values[end + index];
        ensure!(
            if expected.is_boolean() {
                actual.is_boolean()
            } else {
                actual.is_u64()
            },
            "RESULT_TYPE"
        );
        record(suite, id.into(), actual == &expected);
    }
    Ok((failures, ran))
}

fn red_before(failures: &BTreeSet<String>) -> bool {
    failures.contains("public-AC-1/last-two")
        && failures.contains("private-AC-1/last-twenty-one")
        && !failures.iter().any(|s| s.starts_with("regression/"))
}

fn reference() -> String {
    let ends = (1..=21)
        .map(|n| format!("n === {n}"))
        .collect::<Vec<_>>()
        .join(" || ");
    source(&format!("p <= n && !(p === n && ({ends}))"))
}

pub fn preflight(base: &str) -> Result<()> {
    ensure!(base == source(ORIGINAL), "BASE_MISMATCH");
    let red = measure(base)?;
    ensure!(red_before(&red.failures), "NOT_REPRODUCED");
    ensure!(measure(&reference())?.failures.is_empty(), "CONTROL");
    Ok(())
}

pub struct Verdict {
    pub failures: BTreeSet<String>,
    pub repairable: bool,
    pub evidence: Value,
}

pub fn verify(content: &str, plan: &Value) -> Result<Verdict> {
    let expr = content
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(SUFFIX))
        .context("FIXED_SOURCE")?;
    let report = pager::verify(expr)?;
    let actual = measure(content)?;
    ensure!(
        report.agrees(&actual.values)
            && actual.failures.len()
                == report.ac1_failures
                    + report.ac2_failures
                    + report.regression_failures
                    + report.runtime_failures
            && report.passed() == actual.failures.is_empty(),
        "EVALUATOR_DISAGREEMENT"
    );
    let mut evidence = json!({"measured":actual,"ran":actual.ran,"report":report});
    if !actual.failures.is_empty() {
        ensure!(actual == measure(content)?, "FLAKY");
        return Ok(Verdict {
            failures: actual.failures,
            repairable: report.repairable(),
            evidence,
        });
    }
    let red = measure(&source(ORIGINAL))?;
    ensure!(red_before(&red.failures), "NOT_REPRODUCED");
    evidence["red-before"] = json!(red);
    let good = measure(&reference())?;
    ensure!(good.failures.is_empty(), "CONTROL");
    evidence["good-reference"] = json!(good);
    for (id, replacement, p, n) in MUTATIONS {
        let (suite, case_id) = case(p, n);
        ensure!(
            plan["mutations"][id] == json!({"suite":suite,"caseId":case_id}),
            "WITNESS_MISMATCH"
        );
        ensure!(replacement != expr, "EQUIVALENT_MUTATION");
        let mutated = measure(&source(replacement))?;
        ensure!(
            mutated.failures.contains(&format!("{suite}/{case_id}")),
            "UNDETECTED {id}"
        );
        evidence[id] = json!(mutated);
    }
    Ok(Verdict {
        failures: actual.failures,
        repairable: false,
        evidence,
    })
}

const MUTATIONS: [(&str, &str, usize, usize); 2] = [
    ("bad-boundary", ORIGINAL, 21, 21),
    ("always-off", "false", 19, 20),
];

fn replay(record: &Value, content: &str) -> Result<(BTreeSet<String>, Runs)> {
    ensure!(
        record["source"] == content && record["exit"] == 0,
        "RUN_MISMATCH"
    );
    let (failures, ran) = inspect(record["values"].as_array().context("NO_MEASUREMENTS")?)?;
    ensure!(record["failures"] == json!(failures), "FAILURE_MISMATCH");
    Ok((failures, ran))
}

fn reports(plan: &Value, mut ran: Runs, binding: &str, root: &str) -> Result<Vec<Value>> {
    let tests = plan["tests"].as_object().context("NO_PLAN")?;
    ensure!(tests.len() == ran.len(), "INCOMPLETE_REPORTS");
    ran.iter_mut()
        .map(|(&id, cases)| {
            let mut expected: Vec<String> =
                serde_json::from_value(tests.get(id).context("NO_SUITE")?.clone())?;
            expected.sort_unstable();
            cases.sort_unstable();
            ensure!(
                !cases.is_empty()
                    && *cases == expected
                    && cases.windows(2).all(|pair| pair[0] != pair[1]),
                "CASES_MISMATCH {id}"
            );
            Ok(json!({
                "id": id,
                "result": "PASS",
                "ran": cases,
                "artifact": hash(&json!([binding,root,id]))
            }))
        })
        .collect()
}

pub fn proof(plan: &Value, binding: &str, evidence: &Value) -> Result<Value> {
    let measured = &evidence["measured"];
    let content = measured["source"].as_str().context("MISSING_SOURCE")?;
    let expr = content
        .strip_prefix(PREFIX)
        .and_then(|s| s.strip_suffix(SUFFIX))
        .context("FIXED_SOURCE")?;
    let report = pager::verify(expr)?;
    ensure!(
        report.passed() && json!(report) == evidence["report"],
        "REPORT_MISMATCH"
    );
    let (failures, mut ran) = replay(measured, content)?;
    ensure!(json!(ran) == evidence["ran"], "RUN_IDS_MISMATCH");
    ensure!(
        failures.is_empty() && report.agrees(measured["values"].as_array().unwrap()),
        "CANDIDATE_FAILED"
    );
    ran.insert(
        "static",
        [
            "fixed-source",
            "return-type",
            "expression-limits",
            "node-exit",
        ]
        .map(String::from)
        .to_vec(),
    );

    let (red, _) = replay(&evidence["red-before"], &source(ORIGINAL))?;
    ensure!(red_before(&red), "NOT_REPRODUCED");
    let (positive, _) = replay(&evidence["good-reference"], &reference())?;
    ensure!(positive.is_empty(), "CONTROL");
    let mut controls = vec!["red-before".to_owned(), "good-reference".to_owned()];
    ensure!(
        plan["mutations"].as_object().context("NO_MUTATIONS")?.len() == MUTATIONS.len(),
        "MUTATION_SET"
    );
    let mut mutations = Vec::new();
    for (id, replacement, p, n) in MUTATIONS {
        let (suite, case_id) = case(p, n);
        let witness = json!({"suite":suite,"caseId":case_id});
        ensure!(
            plan["mutations"][id] == witness && replacement != expr,
            "WITNESS_MISMATCH"
        );
        let (detected, _) = replay(&evidence[id], &source(replacement))?;
        ensure!(
            detected.contains(&format!("{suite}/{case_id}")),
            "UNDETECTED {id}"
        );
        controls.push(id.to_owned());
        mutations.push(
            json!({"id":id,"outcome":"KILLED","detectedBy":witness,"artifact":hash(&evidence[id])}),
        );
    }
    ran.insert("control", controls);
    let reports = reports(plan, ran, binding, &hash(evidence))?;
    Ok(
        json!({"binding":binding,"positiveControl":"PASS","verified":true,"reports":reports,"mutations":mutations}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan() -> Value {
        let revision = crate::contract::parse(include_bytes!(
            "../../verification/fixtures/pager-revision.json"
        ))
        .unwrap();
        let plan = &revision["plan"];
        json!({"tests":suites(plan).unwrap(),"mutations":plan["mutations"]})
    }

    #[test]
    fn proof_requires_observed_cases_instead_of_trusting_plan_counts() {
        let plan = plan();
        let evidence = verify(&source(&pager::good_expression()), &plan)
            .unwrap()
            .evidence;
        let result = proof(&plan, "E", &evidence).unwrap();
        let reports = result["reports"].as_array().unwrap();
        assert_eq!(reports.len(), 8);
        assert_eq!(
            reports
                .iter()
                .map(|r| r["ran"].as_array().unwrap().len())
                .sum::<usize>(),
            4368
        );
        assert_eq!(result["mutations"].as_array().unwrap().len(), 2);
        for suite in ["private-AC-1", "regression", "runtime", "static", "control"] {
            let mut wrong = plan.clone();
            wrong["tests"][suite][0] = json!("unobserved");
            assert!(proof(&wrong, "E", &evidence).is_err(), "{suite}");
        }
        let mut extra = plan.clone();
        extra["mutations"]["unknown"] = json!({"suite":"private-AC-1","caseId":"single"});
        assert!(proof(&extra, "E", &evidence).is_err());
    }

    #[test]
    fn missing_bad_or_unobserved_control_results_never_create_a_receipt() {
        let plan = plan();
        let evidence = verify(&source(&pager::good_expression()), &plan)
            .unwrap()
            .evidence;
        for name in [
            "report",
            "red-before",
            "good-reference",
            "always-off",
            "bad-boundary",
            "measured",
        ] {
            let mut partial = evidence.clone();
            partial.as_object_mut().unwrap().remove(name);
            assert!(proof(&plan, "E", &partial).is_err(), "{name}");
        }
        let mut modified = evidence.clone();
        modified["bad-boundary"]["values"] = modified["good-reference"]["values"].clone();
        modified["bad-boundary"]["failures"] = json!([]);
        assert!(proof(&plan, "E", &modified).is_err());
        for (path, bad) in [
            ("/ran/regression/0", json!("unobserved")),
            ("/measured/values/0", json!(0)),
            ("/measured/values/4357", json!(true)),
            ("/measured/values/4359", json!(3)),
            ("/measured/exit", json!(1)),
            ("/good-reference/exit", json!(1)),
            ("/always-off/values", json!([])),
        ] {
            let mut altered = evidence.clone();
            *altered.pointer_mut(path).unwrap() = bad;
            assert!(proof(&plan, "E", &altered).is_err(), "{path}");
        }
    }
}
