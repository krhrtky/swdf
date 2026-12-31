use super::*;
use crate::local::git::Repository;

fn api(file: &str, method: &str, behavior: &str) -> Api {
    Api {
        file: file.into(),
        method: method.into(),
        behavior: behavior.into(),
    }
}

fn plan(api: &Api) -> Value {
    json!({"allow":[api.file],"tests":api.suites(),"mutations":api.mutations()})
}

fn assert_grid(behavior: &str, values: &Value) {
    let points = pager::representatives();
    let totals: Vec<_> = (1..=21).map(f64::from).collect();
    for (i, &p) in points.iter().enumerate() {
        for (j, &n) in points.iter().enumerate() {
            let domain = totals.contains(&p) && totals.contains(&n) && p <= n;
            let expected = match behavior {
                "next" if domain => p < n,
                "next" => p >= 1. && p <= n,
                "last" => domain && p == n,
                "first" => domain && p == 1.,
                other => {
                    let limit: f64 = other.strip_prefix("threshold-").unwrap().parse().unwrap();
                    domain && p <= limit
                }
            };
            assert_eq!(
                values[i * points.len() + j],
                expected,
                "{behavior}({p}, {n})"
            );
        }
    }
}

#[test]
fn a39_replays_each_boolean_api_from_its_own_git_blob_before_and_after_merge() -> Result<()> {
    let cases = [
        (
            api("src/pager.ts", "canNext", "next"),
            json!({"last":true,"forward":true,"passed":false}),
            json!({"last":false,"forward":true,"passed":true}),
        ),
        (
            api("src/search.ts", "isLastResultPage", "last"),
            json!({"last":false,"forward":false,"passed":false}),
            json!({"last":true,"forward":false,"passed":true}),
        ),
        (
            api("src/Archive_2-view.ts", "startsHere", "first"),
            json!({"last":false,"forward":false,"passed":false}),
            json!({"last":false,"forward":true,"passed":true}),
        ),
        (
            api("src/warehouse.ts", "lowStock", "threshold-5"),
            json!({"atThreshold":false,"aboveThreshold":false,"passed":false}),
            json!({"atThreshold":true,"aboveThreshold":false,"passed":true}),
        ),
    ];
    let dir = tempfile::tempdir()?;
    let repo = Repository::open(dir.path(), true)?;
    let sources = cases
        .iter()
        .map(|(profile, ..)| (profile.file.clone(), profile.original()))
        .collect();
    repo.seed(&sources)?;
    for (profile, before, after) in cases {
        let base = repo.tip()?;
        let src = repo.source_at(&base, &profile.file)?;
        assert_eq!(profile.input()["base"][&profile.file], src);
        profile.preflight(&src)?;
        assert_eq!(profile.observe(&src)?, before);
        let answer = profile.answer();
        let content = profile.source(profile.expression(&answer)?);
        assert!(profile.preflight(&content).is_err());
        let candidate = repo.freeze_at(
            &profile.file,
            &content,
            &base,
            &format!("refs/swdf/101/{}", profile.behavior),
            "Check the requested boundary",
        )?;
        let plan = plan(&profile);
        let verdict = profile.verify(&repo.source_at(&candidate.head, &profile.file)?, &plan)?;
        assert!(verdict.failures.is_empty());
        let binding = hash(&json!(candidate));
        let proof = profile.proof(&plan, &binding, &verdict.evidence)?;
        assert_eq!(proof["binding"], binding);
        let reports = proof["reports"].as_array().unwrap();
        assert_eq!(reports.len(), 8);
        assert_eq!(
            reports
                .iter()
                .map(|r| r["ran"].as_array().unwrap().len())
                .sum::<usize>(),
            4366
        );
        let mutations = proof["mutations"].as_array().unwrap();
        assert_eq!(mutations.len(), 2);
        for mutation in mutations {
            let id = mutation["id"].as_str().unwrap();
            assert_eq!(mutation["outcome"], "KILLED");
            assert_eq!(mutation["detectedBy"], plan["mutations"][id]);
        }
        assert_grid(&profile.behavior, &verdict.evidence["measured"]["values"]);
        let merged = repo.merge(&base, &candidate)?;
        let integrated = repo.source_at(&merged.head, &profile.file)?;
        assert_eq!(profile.observe(&integrated)?, after);
    }
    Ok(())
}

#[test]
fn declarations_scope_and_expression_boundaries_are_checked_before_execution() -> Result<()> {
    let profile = api("src/defs.ts", "canNext", "last");
    for invalid in [
        api("src/../escape.ts", "m", "last"),
        api("src/other.js", "m", "last"),
        api("src/ok.ts", "m(){}", "last"),
        api("src/ok.ts", "NaN", "last"),
        api("src/ok.ts", "globalThis", "last"),
        api("src/ok.ts", "m", "unknown"),
    ] {
        assert!(invalid.validate().is_err());
        assert!(invalid.observe(&invalid.original()).is_err());
    }
    assert_eq!(profile.input()["publicCases"][0]["expected"], true);
    let mut answer = profile.answer();
    for wrong in [
        profile.original(),
        profile.source("process.exit(0)"),
        profile.source("p === 22"),
        profile.source("true").replace("p < 1", "p <= 1"),
    ] {
        answer["changes"][0]["content"] = json!(wrong);
        assert!(profile.expression(&answer).is_err());
        assert!(profile.verify(&wrong, &plan(&profile)).is_err());
    }
    let mut other = profile.answer();
    other["changes"][0]["file"] = json!("src/other.ts");
    assert!(profile.expression(&other).is_err());
    let public_only = profile.source("p === 2 && n === 2");
    let failed = profile.verify(&public_only, &plan(&profile))?;
    assert!(failed.repairable && failed.failures.contains("private-AC-1/page-21-21"));
    assert_eq!(
        profile.observe(&public_only)?,
        json!({"last":true,"forward":false,"passed":false})
    );
    let regression = profile.verify(&profile.source("p === n"), &plan(&profile))?;
    assert!(!regression.repairable && !regression.failures.is_empty());
    assert!(
        regression
            .failures
            .iter()
            .all(|id| id.starts_with("regression/"))
    );
    Ok(())
}

#[test]
fn invalid_provenance_or_forged_measurements_cannot_produce_a_receipt() -> Result<()> {
    let profile = api("src/search.ts", "findLast", "last");
    let plan = plan(&profile);
    let content = profile.source(profile.expression(&profile.answer())?);
    let evidence = profile.verify(&content, &plan)?.evidence;
    profile.proof(&plan, "binding", &evidence)?;
    for (path, bad) in [
        ("/api/file", json!("src/other.ts")),
        ("/measured/exit", json!(1)),
        ("/measured/values/0", json!(true)),
        ("/ran/private-AC-1/0", json!("other")),
        ("/red-before/values", json!([])),
        ("/bad-other/values/0", json!(0)),
        ("/bad-boundary/failures", json!([])),
        ("/good-reference/source", json!(profile.original())),
    ] {
        let mut forged = evidence.clone();
        *forged.pointer_mut(path).unwrap() = bad;
        assert!(profile.proof(&plan, "binding", &forged).is_err(), "{path}");
    }
    for path in [
        "/allow/0",
        "/tests/regression/0",
        "/mutations/bad-other/caseId",
    ] {
        let mut forged = plan.clone();
        *forged.pointer_mut(path).unwrap() = json!("other");
        assert!(
            profile.proof(&forged, "binding", &evidence).is_err(),
            "{path}"
        );
    }
    Ok(())
}

#[test]
fn stock_threshold_is_an_exact_decimal_parameter_of_the_profile() -> Result<()> {
    let stock = |n: &str| api("src/warehouse.ts", "lowStock", &format!("threshold-{n}"));
    for malformed in [
        "", "1", "20", "21", "05", "+5", " 5", "5.0", "５", "5e0", "5\n",
    ] {
        assert!(stock(malformed).validate().is_err(), "{malformed}");
    }
    for limit in 2..=19 {
        let profile = stock(&limit.to_string());
        profile.validate()?;
        let cases = profile.input()["publicCases"].clone();
        assert_eq!(cases[0]["args"], json!([limit, 20]));
        assert_eq!(cases[0]["expected"], true);
        assert_eq!(cases[1]["args"], json!([limit + 1, 20]));
        assert_eq!(cases[1]["expected"], false);
        let tests = profile.suites();
        let alarm = limit * (43 - limit) / 2;
        assert_eq!(tests["private-AC-1"].as_array().unwrap().len(), alarm - 1);
        assert_eq!(
            tests["private-AC-2"].as_array().unwrap().len(),
            231 - alarm - 1
        );
        let answer = profile.answer();
        let check = pager::predicate(profile.expression(&answer)?)?;
        for n in 1..=21 {
            for p in 1..=n {
                assert_eq!(check(p as f64, n as f64), p <= limit);
            }
        }
    }
    Ok(())
}

#[test]
fn inventory_alerts_detect_off_by_one_changes_and_preserve_invalid_inputs() -> Result<()> {
    let stock = |n| api("src/alert.ts", "needsRestock", &format!("threshold-{n}"));
    for limit in [2, 19] {
        let profile = stock(limit);
        let plan = plan(&profile);
        let content = profile.source(profile.expression(&profile.answer())?);
        profile.preflight(&profile.original())?;
        let verdict = profile.verify(&content, &plan)?;
        assert_grid(&profile.behavior, &verdict.evidence["measured"]["values"]);
        let proof = profile.proof(&plan, "E", &verdict.evidence)?;
        for (i, id, p, ac) in [
            (0, "threshold-too-low", limit, 1),
            (1, "threshold-too-high", limit + 1, 2),
        ] {
            let case_id = format!("stock-{p}-21");
            let suite = format!("private-AC-{ac}");
            assert_eq!(proof["mutations"][i]["id"], id);
            assert_eq!(
                proof["mutations"][i]["detectedBy"],
                json!({"suite":suite,"caseId":case_id})
            );
            assert!(
                verdict.evidence[id]["failures"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(format!("{suite}/{case_id}")))
            );
        }
        assert!(stock(6).proof(&plan, "E", &verdict.evidence).is_err());
    }
    let profile = stock(5);
    let simple = profile.verify(&profile.source("p <= 5"), &plan(&profile))?;
    assert!(!simple.repairable && !simple.failures.is_empty());
    assert!(
        simple
            .failures
            .iter()
            .all(|name| name.starts_with("regression/"))
    );
    let old_answer = stock(4).answer();
    let wrong = profile.verify(
        &profile.source(profile.expression(&old_answer)?),
        &plan(&profile),
    )?;
    assert!(wrong.repairable && wrong.failures.contains("runtime/atThreshold"));
    assert!(
        profile
            .proof(&plan(&profile), "E", &wrong.evidence)
            .is_err()
    );
    Ok(())
}
