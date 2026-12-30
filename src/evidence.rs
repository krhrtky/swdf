use crate::{candidate::static_check, digest};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

type Check<T> = Result<T, &'static str>;
type Cases<'a> = BTreeMap<(&'a str, &'a str), &'a Value>;

pub fn decide(op: &str, args: &[Value]) -> Result<Value, String> {
    match (op, args) {
        ("evidence.verify", [plan, candidate, profile, proof, artifacts]) => {
            verify(plan, candidate, profile, proof, artifacts)?;
            Ok(Value::Null)
        }
        ("evidence.repairable", [plan, candidate, profile, proof, artifacts, failures]) => {
            let ids = repairable(plan, candidate, profile, proof, artifacts, failures)?;
            Ok(Value::from(ids))
        }
        _ => Err("EVIDENCE".into()),
    }
}

fn bound(record: &Value, report: &Value, plan: &Value, proof: &Value) -> bool {
    record["id"] == report["id"]
        && record["binding"] == proof["binding"]
        && record["verifier"] == plan["inputs"]["verifier"]
        && record["environment"] == plan["inputs"]["environment"]
        && record["exit"] == 0
}

fn ids_match(rows: &[Value], ids: &Value) -> bool {
    let Some(ids) = ids.as_array() else {
        return false;
    };
    let names: BTreeSet<_> = ids.iter().filter_map(Value::as_str).collect();
    let actual: BTreeSet<_> = rows.iter().filter_map(|row| row["id"].as_str()).collect();
    names.len() == ids.len() && actual.len() == rows.len() && names == actual
}

fn passed(row: &Value) -> bool {
    row["result"] == "PASS" && row.get("expected").is_some() && row["actual"] == row["expected"]
}

fn verify_report(record: &Value, report: &Value) -> Check<()> {
    let rows = record["cases"].as_array().ok_or("CASES")?;
    if !ids_match(rows, &report["ran"])
        || rows
            .iter()
            .any(|row| !passed(row) || row.get("suite").is_some_and(|suite| suite != &report["id"]))
    {
        return Err("CASES");
    }
    Ok(())
}

fn cases<'a>(profile: &'a Value, group: &str, only: Option<&str>) -> Check<Cases<'a>> {
    let mut tests = Cases::new();
    for (suite, entries) in profile[group].as_object().ok_or("CONTROL")? {
        if only.is_some_and(|id| id != suite) {
            continue;
        }
        for (id, test) in entries.as_object().ok_or("CONTROL")? {
            if group == "business" && !matches!(id.as_str(), "boundary" | "counterexample") {
                continue;
            }
            tests.insert((suite.as_str(), id.as_str()), test);
        }
    }
    if tests.is_empty() {
        return Err("CONTROL");
    }
    Ok(tests)
}

fn matches_case(row: &Value, test: &Value) -> bool {
    row.get("file") == test.get("file")
        && row.get("expected") == test.get("expected")
        && test.get("expected").is_some()
}

fn observed(rows: &Value, tests: &Cases, accept: impl Fn(&Value) -> bool) -> bool {
    let Some(rows) = rows.as_array() else {
        return false;
    };
    let mut seen = BTreeSet::new();
    rows.len() == tests.len()
        && rows.iter().all(|row| {
            let (Some(suite), Some(id)) = (row["suite"].as_str(), row["id"].as_str()) else {
                return false;
            };
            seen.insert((suite, id))
                && tests
                    .get(&(suite, id))
                    .is_some_and(|test| matches_case(row, test))
                && accept(row)
        })
}

fn same_mutations(observed: &Value, reported: &Value) -> Check<bool> {
    fn index(rows: &Value) -> Check<BTreeMap<&str, &Value>> {
        let mut index = BTreeMap::new();
        for row in rows.as_array().ok_or("CONTROL")? {
            let id = row["id"].as_str().ok_or("CONTROL")?;
            if index.insert(id, row).is_some() {
                return Err("CONTROL");
            }
        }
        Ok(index)
    }
    Ok(index(observed)? == index(reported)?)
}

fn check_controls(
    control: &Value,
    candidate: &Value,
    profile: &Value,
    proof: &Value,
    tests: &Cases,
) -> Check<()> {
    let before = &control["before"];
    let red = &before["red"];
    let target = &profile["red"];
    let reference = match profile["modules"].as_object() {
        Some(modules) => Value::Object(
            modules
                .iter()
                .map(|(file, module)| (file.clone(), digest(&module["reference"]).into()))
                .collect(),
        ),
        None => digest(&profile["reference"]).into(),
    };
    let id = (
        target["suite"].as_str().ok_or("CONTROL")?,
        target["caseId"].as_str().ok_or("CONTROL")?,
    );
    if before["base"] != candidate["parents"][0]
        || !static_check::valid(profile, &reference, &control["toolchain"])
        || red["suite"] != id.0
        || red["id"] != id.1
        || !matches_case(red, tests.get(&id).ok_or("CONTROL")?)
        || red["result"] != "FAIL"
        || red["actual"] != target["actual"]
        || red["actual"] == red["expected"]
        || !observed(
            &before["regression"],
            &cases(profile, "cases", Some("regression"))?,
            passed,
        )
        || !observed(
            &before["business"],
            &cases(profile, "business", None)?,
            passed,
        )
        || !observed(&control["positive"], tests, passed)
        || !same_mutations(&control["mutations"], &proof["mutations"])?
    {
        return Err("CONTROL");
    }
    Ok(())
}

fn check_mutation(
    record: &Value,
    report: &Value,
    plan: &Value,
    profile: &Value,
    source: &Value,
    tests: &Cases,
) -> Check<()> {
    let id = report["id"].as_str().ok_or("CAPABILITY")?;
    let witness = plan["mutations"].get(id).ok_or("CAPABILITY")?;
    let defect = profile["defects"].get(id).ok_or("CAPABILITY")?;
    let file = defect
        .get("file")
        .unwrap_or(&profile["file"])
        .as_str()
        .ok_or("CAPABILITY")?;
    let (module, original) = match profile.get("modules") {
        Some(modules) => (&modules[file], &source[file]),
        None => (profile, source),
    };
    let prefix = module["prefix"].as_str().ok_or("CAPABILITY")?;
    let suffix = module["suffix"].as_str().ok_or("CAPABILITY")?;
    let checksum = |value: &Value| -> Check<String> {
        let expression = value.as_str().ok_or("CAPABILITY")?;
        Ok(digest(&Value::String(format!(
            "{prefix}{expression}{suffix}"
        ))))
    };
    let patch = &record["patch"];
    let after = if profile.get("modules").is_some() {
        let mut sources = source.clone();
        *sources.get_mut(file).ok_or("CAPABILITY")? = record["after"].clone();
        sources
    } else {
        record["after"].clone()
    };
    let target = (
        witness["suite"].as_str().ok_or("CAPABILITY")?,
        witness["caseId"].as_str().ok_or("CAPABILITY")?,
    );
    if record["outcome"] != "KILLED"
        || !static_check::valid(profile, &after, &record["toolchain"])
        || record["witness"] != *witness
        || report["detectedBy"] != *witness
        || tests.get(&target).ok_or("CAPABILITY")?.get("file") != defect.get("file")
        || record["before"] != *original
        || record["before"] == record["after"]
        || patch["file"] != file
        || patch["anchor"] != defect["anchor"]
        || patch["replacement"] != defect["replacement"]
        || record["before"] != checksum(&patch["before"])?
        || record["after"] != checksum(&defect["replacement"])?
        || !observed(&record["cases"], tests, |row| {
            if row.get("file") != defect.get("file") {
                return passed(row);
            }
            let failure = row["result"] == "FAIL" && row["actual"] != row["expected"];
            if row["suite"] == target.0 && row["id"] == target.1 {
                return failure && row["actual"] == defect["actual"];
            }
            passed(row) || failure
        })
    {
        return Err("CAPABILITY");
    }
    Ok(())
}

fn verify(
    plan: &Value,
    candidate: &Value,
    profile: &Value,
    proof: &Value,
    artifacts: &Value,
) -> Check<()> {
    let mut records = BTreeMap::new();
    for report in proof["reports"].as_array().ok_or("REPORTS")? {
        let record = &artifacts[report["artifact"].as_str().ok_or("ARTIFACT")?];
        if !bound(record, report, plan, proof) {
            return Err("ARTIFACT");
        }
        verify_report(record, report)?;
        let id = report["id"].as_str().ok_or("REPORTS")?;
        if records.insert(id, record).is_some() {
            return Err("REPORTS");
        }
    }
    let code = records.get("static").ok_or("CONTROL")?;
    if code["head"] != candidate["head"]
        || code["tree"] != candidate["tree"]
        || !static_check::valid(profile, &code["source"], &code["toolchain"])
    {
        return Err("CONTROL");
    }
    for suite in profile["cases"].as_object().ok_or("CONTROL")?.keys() {
        let rows = &records.get(suite.as_str()).ok_or("CONTROL")?["cases"];
        if !observed(rows, &cases(profile, "cases", Some(suite))?, passed) {
            return Err("CONTROL");
        }
    }
    let tests = cases(profile, "cases", None)?;
    check_controls(
        records.get("control").ok_or("CONTROL")?,
        candidate,
        profile,
        proof,
        &tests,
    )?;
    for mutation in proof["mutations"].as_array().ok_or("CAPABILITY")? {
        let record = &artifacts[mutation["artifact"].as_str().ok_or("ARTIFACT")?];
        if !bound(record, mutation, plan, proof) {
            return Err("ARTIFACT");
        }
        check_mutation(record, mutation, plan, profile, &code["source"], &tests)?;
    }
    Ok(())
}

fn repairable(
    plan: &Value,
    candidate: &Value,
    profile: &Value,
    proof: &Value,
    artifacts: &Value,
    failures: &Value,
) -> Check<Vec<String>> {
    if !proof["mutations"].as_array().is_some_and(Vec::is_empty)
        || proof["positiveControl"] != "UNKNOWN"
    {
        return Err("INCOMPLETE");
    }
    let mut pending: BTreeSet<_> = plan["tests"]
        .as_object()
        .ok_or("INCOMPLETE")?
        .keys()
        .map(String::as_str)
        .collect();
    pending.remove("control");
    let mut failed = Vec::new();
    for report in proof["reports"].as_array().ok_or("INCOMPLETE")? {
        let id = report["id"].as_str().ok_or("INCOMPLETE")?;
        let record = &artifacts[report["artifact"].as_str().ok_or("INCOMPLETE")?];
        let rows = record["cases"].as_array().ok_or("INCOMPLETE")?;
        let verdict = |row: &Value| matches!(row["result"].as_str(), Some("PASS" | "FAIL"));
        if !pending.remove(id)
            || !bound(record, report, plan, proof)
            || !ids_match(rows, &plan["tests"][id])
            || !ids_match(rows, &report["ran"])
            || !verdict(report)
            || !rows.iter().all(verdict)
        {
            return Err("INCOMPLETE");
        }
        if id == "static" {
            if report["result"] != "PASS"
                || record["head"] != candidate["head"]
                || record["tree"] != candidate["tree"]
                || !static_check::valid(profile, &record["source"], &record["toolchain"])
            {
                return Err("INCONSISTENT");
            }
            verify_report(record, report)?;
            continue;
        }
        if !observed(
            &record["cases"],
            &cases(profile, "cases", Some(id))?,
            |row| {
                let actual = &row["actual"];
                (actual.is_boolean()
                    || actual
                        .as_i64()
                        .is_some_and(|i| i.unsigned_abs() <= 9_007_199_254_740_991))
                    && (row["result"] == "PASS") == (row["expected"] == *actual)
            },
        ) || (report["result"] == "FAIL") != rows.iter().any(|row| row["result"] == "FAIL")
        {
            return Err("INCONSISTENT");
        }
        for row in rows.iter().filter(|row| row["result"] == "FAIL") {
            let case = row["id"].as_str().ok_or("INCOMPLETE")?;
            failed.push(format!("{id}/{case}"));
        }
    }
    let mut expected: Vec<_> = failures
        .as_array()
        .ok_or("INCOMPLETE")?
        .iter()
        .map(|id| id.as_str().ok_or("INCOMPLETE"))
        .collect::<Check<_>>()?;
    failed.sort_unstable();
    expected.sort_unstable();
    if !pending.is_empty() || failed.is_empty() || failed != expected {
        return Err("INCOMPLETE");
    }
    Ok(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_repair_requires_each_reported_failure_to_disagree_with_its_approved_oracle() {
        let plan =
            json!({"inputs":{"verifier":"v","environment":"e"},"tests":{"runtime":["a","b"]}});
        let profile = json!({"cases":{"runtime":{
            "a":{"file":"count.ts","expected":1},"b":{"file":"next.ts","expected":true}
        }}});
        let proof = json!({"binding":"trial","positiveControl":"UNKNOWN","mutations":[],
            "reports":[{"id":"runtime","artifact":"ref","ran":["a","b"],"result":"FAIL"}]});
        let artifacts = json!({"ref":{"id":"runtime","binding":"trial","exit":0,"verifier":"v","environment":"e",
        "cases":[
            {"suite":"runtime","id":"b","file":"next.ts","result":"PASS","expected":true,"actual":true},
            {"suite":"runtime","id":"a","file":"count.ts","result":"FAIL","expected":1,"actual":2}
        ]}});
        let review = |records: &Value| {
            repairable(
                &plan,
                &Value::Null,
                &profile,
                &proof,
                records,
                &json!(["runtime/a"]),
            )
        };
        assert_eq!(review(&artifacts).unwrap(), ["runtime/a"]);
        for (field, value) in [
            ("actual", json!(1)),
            ("expected", json!(3)),
            ("file", json!("next.ts")),
        ] {
            let mut changed = artifacts.clone();
            changed["ref"]["cases"][1][field] = value;
            assert_eq!(review(&changed), Err("INCONSISTENT"));
        }
        let mut duplicate = artifacts.clone();
        duplicate["ref"]["cases"][1]["id"] = json!("b");
        assert_eq!(review(&duplicate), Err("INCOMPLETE"));
    }
}
