#![cfg(feature = "typescript")]

use anyhow::{Context, Result};
use serde_json::{Value, json};
use swdf::{
    call,
    candidate::{Candidate, validate_plan},
    candidate_git::{fetch_candidate, git, init_fixture},
    digest, runner,
};
use tempfile::TempDir;

struct Example {
    dir: TempDir,
    order: Value,
    config: Value,
    answers: Vec<Value>,
}

impl Example {
    fn new(multi: bool) -> Result<Self> {
        let mut example: Value = serde_json::from_str(if multi {
            include_str!("../examples/pager/multi.json")
        } else {
            include_str!("../examples/pager/single.json")
        })?;
        let dir = tempfile::tempdir()?;
        let mut order = example["order"].take();
        order["base"] = init_fixture(dir.path(), &example["base"])?.into();
        Ok(Self {
            dir,
            order,
            config: example["config"].take(),
            answers: serde_json::from_value(example["answers"].take())?,
        })
    }
    fn plan(&self) -> Result<Value> {
        let mut template: Value = serde_json::from_str(include_str!("../spec/example.json"))?;
        let mut plan = template["plan"].take();
        for key in ["tests", "mutations", "allow"] {
            plan[key] = self.config[key].clone();
        }
        plan["orderDigest"] = digest(&self.order).into();
        plan["profileDigest"] = digest(&self.config).into();
        plan["policyDigest"] = call("policyDigest", &[plan.clone()])?;
        Ok(plan)
    }
    fn service(&self) -> Result<Candidate> {
        Candidate::fixture(self.dir.path(), &self.config, self.answers.clone())
    }
    fn build(&self, answer: &Value) -> Result<Value> {
        Candidate::fixture(self.dir.path(), &self.config, vec![answer.clone()])?.build(
            &self.order,
            &self.plan()?,
            1,
            &Value::Null,
            &json!([]),
            &Value::Null,
        )
    }
    fn git(&self, args: &[&str]) -> Result<String> {
        Ok(git(self.dir.path(), args, None)?.trim_end().into())
    }
    fn commit(&self, tree: &str, parent: &str) -> Result<String> {
        self.git(&[
            "commit-tree",
            tree,
            "-p",
            parent,
            "-m",
            "Introduce a different Git parent",
        ])
    }
}

fn rejected<T>(actual: Result<T>, code: &str) {
    assert_eq!(actual.err().map(|e| e.to_string()).as_deref(), Some(code));
}

#[test]
fn a04_a07_private_cases_detect_a_public_only_fix_then_verify_the_exact_recovered_commit()
-> Result<()> {
    let f = Example::new(false)?;
    let service = f.service()?;
    let order = &f.order;
    let plan = f.plan()?;
    let profile = &f.config["profile"];
    for kind in [Value::Null, json!("boolean")] {
        let mut specified = profile.clone();
        specified["returnType"] = kind;
        rejected(validate_plan(order, &plan, &specified), "SCOPE");
    }
    let before = service.preflight(order, &plan)?;
    assert_eq!(before["red"]["actual"], true);
    assert_eq!(before["red"]["expected"], false);
    assert_eq!(before["business"].as_array().unwrap().len(), 4);
    let first = f.build(&f.answers[0])?;
    let failed = service.verify(order, &plan, &first)?;
    let failed_ids = call(
        "evidence.repairable",
        &[
            plan.clone(),
            first.clone(),
            profile.clone(),
            failed["proof"].clone(),
            failed["artifacts"].clone(),
            failed["failures"].clone(),
        ],
    )?;
    let ids: Vec<String> = serde_json::from_value(failed_ids)?;
    assert_eq!(
        ids.iter()
            .filter(|id| id.starts_with("private-AC-1/"))
            .count(),
        19
    );
    assert!(ids.iter().all(|id| !id.starts_with("public-")));
    assert_eq!(failed["proof"]["mutations"], json!([]));
    let second = service.build(order, &plan, 2, &first, &failed["failures"], &Value::Null)?;
    assert_eq!(second["parents"], json!([order["base"]]));
    assert_ne!(first["head"], second["head"]);
    let dir = tempfile::tempdir()?;
    git(
        dir.path(),
        &["init", "--bare", "--object-format=sha1", "--template="],
        None,
    )?;
    let hash = digest(order);
    let reference = format!("refs/swdf/candidates/{hash}/2");
    fetch_candidate(dir.path(), f.dir.path(), &reference)?;
    let reviewer = Candidate::fixture(dir.path(), &f.config, vec![])?;
    assert_eq!(reviewer.recover(order, &hash, 2)?, second);
    assert!(reviewer.recover(order, &hash, 1)?.is_null());
    let result = reviewer.verify(order, &plan, &second)?;
    assert_eq!(result["failures"], json!([]));
    let proof = &result["proof"];
    let artifacts = &result["artifacts"];
    call(
        "evidence.verify",
        &[
            plan.clone(),
            second.clone(),
            profile.clone(),
            proof.clone(),
            artifacts.clone(),
        ],
    )?;
    assert_ne!(proof["binding"], failed["proof"]["binding"]);
    let cases: Vec<_> = proof["reports"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["id"].as_str().unwrap().contains("-AC-"))
        .flat_map(|r| {
            artifacts[r["artifact"].as_str().unwrap()]["cases"]
                .as_array()
                .unwrap()
        })
        .collect();
    assert_eq!(cases.len(), 210);
    assert_eq!(
        cases.iter().filter(|row| row["actual"] == true).count(),
        190
    );
    for (id, record) in artifacts.as_object().unwrap() {
        assert_eq!(*id, digest(record));
        assert_eq!(record["binding"], proof["binding"]);
    }
    assert_eq!(f.git(&["rev-parse", "main"])?, order["base"]);
    assert_eq!(f.git(&["status", "--porcelain"])?, "");
    f.git(&["update-ref", &reference, first["head"].as_str().unwrap()])?;
    rejected(service.recover(order, &hash, 2), "BINDING");
    Ok(())
}

#[test]
fn a17_same_tree_with_a_different_single_git_parent_is_rejected() -> Result<()> {
    let f = Example::new(false)?;
    let valid = f.build(&f.answers[1])?;
    let service = f.service()?;
    let tree = valid["tree"].as_str().unwrap();
    let other = f.commit(
        &f.git(&["rev-parse", "main^{tree}"])?,
        f.order["base"].as_str().unwrap(),
    )?;
    let wrong = f.commit(tree, &other)?;
    assert_eq!(
        f.git(&["show", "--no-patch", "--format=%T %P", &wrong])?,
        format!("{tree} {other}")
    );
    assert_eq!(
        service.inspect(&f.order, valid["head"].as_str().unwrap(), 1)?,
        valid
    );
    rejected(service.inspect(&f.order, &wrong, 1), "PARENT");
    if let Some(directory) = std::env::var_os("SWDF_TRACE_DIR") {
        let mut candidate = valid;
        candidate["head"] = wrong.into();
        candidate["parents"] = json!([other]);
        let trace = json!({"order":f.order, "candidate":candidate});
        std::fs::write(
            std::path::PathBuf::from(directory).join("parent.json"),
            serde_json::to_vec(&trace)?,
        )?;
    }
    Ok(())
}

#[test]
fn r03_r04_two_files_are_one_diff_from_base_and_all_221_checks_run_for_each_mutation() -> Result<()>
{
    let mut f = Example::new(true)?;
    f.answers[0] = f.answers[1].clone();
    f.answers[0]["changes"].as_array_mut().unwrap().pop();
    f.answers[1]["changes"].as_array_mut().unwrap().reverse();
    let service = f.service()?;
    let plan = f.plan()?;
    let first = f.build(&f.answers[0])?;
    assert_eq!(first["modified"], json!(["src/pager.ts"]));
    let failed = service.verify(&f.order, &plan, &first)?;
    let failures = failed["failures"].as_array().unwrap();
    assert!(failures.contains(&json!("private-AC-3/none-left")));
    let next = service.build(
        &f.order,
        &plan,
        2,
        &first,
        &failed["failures"],
        &Value::Null,
    )?;
    assert_eq!(next["modified"], f.order["files"]);
    let head = next["head"].as_str().unwrap();
    assert_eq!(
        f.git(&["show", "--no-patch", "--format=%P", head])?,
        f.order["base"]
    );
    assert_eq!(
        f.git(&["rev-list", "--count", &format!("main..{head}")])?,
        "1"
    );
    let result = service.verify(&f.order, &plan, &next)?;
    assert_eq!(result["failures"], json!([]));
    let proof = &result["proof"];
    let artifacts = &result["artifacts"];
    call(
        "evidence.verify",
        &[
            plan,
            next,
            f.config["profile"].clone(),
            proof.clone(),
            artifacts.clone(),
        ],
    )?;
    let report = proof["reports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "static")
        .unwrap();
    let types = artifacts[report["artifact"].as_str().unwrap()]["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "type")
        .unwrap();
    let expected = json!({"src/pager.ts":"boolean","src/remaining.ts":"number"});
    assert_eq!(types["expected"], expected);
    assert_eq!(types["actual"], expected);
    let mutations = proof["mutations"].as_array().unwrap();
    assert_eq!(mutations.len(), 3);
    for mutation in mutations {
        assert_eq!(mutation["outcome"], "KILLED");
        let record = &artifacts[mutation["artifact"].as_str().unwrap()];
        let rows = record["cases"].as_array().unwrap();
        assert_eq!(rows.len(), 221);
        let other: Vec<_> = rows
            .iter()
            .filter(|r| r["file"] != record["patch"]["file"])
            .collect();
        assert!(!other.is_empty() && other.iter().all(|r| r["result"] == "PASS"));
    }
    Ok(())
}

#[test]
fn r02_r04_input_identity_does_not_depend_on_public_case_or_criterion_name() -> Result<()> {
    for suite in ["public-AC-1", "public-AC-2"] {
        let mut f = Example::new(false)?;
        let row = f.config["profile"]["cases"]["private-AC-2"]["middle"].clone();
        f.config["profile"]["cases"][suite]["renamed"] = row;
        f.config["tests"][suite]
            .as_array_mut()
            .unwrap()
            .push(json!("renamed"));
        rejected(
            validate_plan(&f.order, &f.plan()?, &f.config["profile"]),
            "PRIVATE_OVERLAP",
        );
        rejected(f.build(&f.answers[1]), "PRIVATE_OVERLAP");
        f.config["profile"]["cases"][suite]["renamed"]["expected"] = false.into();
        rejected(
            validate_plan(&f.order, &f.plan()?, &f.config["profile"]),
            "CONTRADICTION",
        );
    }
    Ok(())
}

#[test]
fn a18_a25_reference_must_match_every_case_and_the_original_defect_must_reproduce() -> Result<()> {
    let mut f = Example::new(false)?;
    let original = f.config["profile"].clone();
    for case in [
        ("private-AC-2", "middle", false),
        ("private-AC-1", "single", true),
    ] {
        f.config["profile"] = original.clone();
        f.config["profile"]["cases"][case.0][case.1]["expected"] = case.2.into();
        rejected(f.service()?.preflight(&f.order, &f.plan()?), "BASIS");
    }
    f.config["profile"] = original.clone();
    f.config["profile"]["cases"]["regression"]["prev"]["expected"] = 0.into();
    rejected(f.service()?.preflight(&f.order, &f.plan()?), "REGRESSION");
    f.config["profile"] = original.clone();
    f.config["profile"]["red"] =
        json!({"suite":"public-AC-2","caseId":"first-of-two","actual":false});
    rejected(
        f.service()?.preflight(&f.order, &f.plan()?),
        "NOT_REPRODUCED",
    );
    f.config["profile"] = original;
    let mut alternative = f.answers[1].clone();
    alternative["changes"][0]["content"] = alternative["changes"][0]["content"]
        .as_str()
        .unwrap()
        .replace("p < n;", "p !== n;")
        .into();
    let result = f
        .service()?
        .verify(&f.order, &f.plan()?, &f.build(&alternative)?)?;
    assert_eq!(result["proof"]["positiveControl"], "PASS");
    assert_eq!(result["failures"], json!([]));
    Ok(())
}

#[test]
fn a03_compare_every_git_entry_including_protected_files_modes_and_binary_blobs() -> Result<()> {
    let f = Example::new(false)?;
    let mut order = f.order.clone();
    let file = order["files"][0].as_str().unwrap().to_string();
    let service = f.service()?;
    let stage = |path: &str, mode: &str, content: &[u8]| -> Result<()> {
        let blob = git(
            f.dir.path(),
            &["hash-object", "-w", "--stdin"],
            Some(content),
        )?;
        f.git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            mode,
            blob.trim(),
            path,
        ])?;
        Ok(())
    };
    let protected = [".github/workflows/ci.yml", "test/pager.ts"];
    for name in protected {
        stage(name, "100644", b"protected")?;
    }
    let base = f.commit(&f.git(&["write-tree"])?, order["base"].as_str().unwrap())?;
    order["base"] = base.clone().into();
    for change in [
        "remove-ci",
        "remove-test",
        "link",
        "mode",
        "extra",
        "move",
        "binary",
        "collision",
        "noop",
    ] {
        f.git(&["read-tree", &base])?;
        match change {
            "remove-ci" => {
                f.git(&["update-index", "--force-remove", protected[0]])?;
            }
            "remove-test" => {
                f.git(&["update-index", "--force-remove", protected[1]])?;
            }
            "link" => stage(&file, "120000", b"../other")?,
            "mode" => stage(&file, "100755", b"changed")?,
            "extra" => stage("src/other.ts", "100644", b"new")?,
            "move" => {
                f.git(&["update-index", "--force-remove", &file])?;
                stage("src/new.ts", "100644", b"moved")?;
            }
            "binary" => stage(&file, "100644", b"not\0text")?,
            "collision" => stage("src/Pager.ts", "100644", b"alias")?,
            "noop" => {}
            _ => unreachable!(),
        }
        let head = f.commit(&f.git(&["write-tree"])?, &base)?;
        rejected(service.inspect(&order, &head, 1), "SCOPE");
        assert_eq!(f.git(&["rev-parse", "main"])?, f.order["base"]);
    }
    Ok(())
}

#[test]
fn r04_disjoint_literals_cannot_be_frozen_even_if_every_pager_observation_matches() -> Result<()> {
    let f = Example::new(false)?;
    for expression in [
        "1 === 2",
        "(17) === ((23))",
        "false === true",
        "!(7 !== (8))",
    ] {
        let mut answer = f.answers[1].clone();
        let content = &mut answer["changes"][0]["content"];
        *content = content
            .as_str()
            .unwrap()
            .replace("return p < n;", &format!("return p < n || ({expression});"))
            .into();
        rejected(f.build(&answer), "SCOPE");
        assert!(f.git(&["for-each-ref", "refs/swdf/candidates"])?.is_empty());
    }
    let good = f.build(&f.answers[1])?;
    let verified = f.service()?.verify(&f.order, &f.plan()?, &good)?;
    assert_eq!(verified["failures"], json!([]));
    let mut deployed = f.config["profile"].clone();
    deployed["staticImage"] = format!("checker@sha256:{}", "b".repeat(64)).into();
    rejected(
        call(
            "evidence.verify",
            &[
                f.plan()?,
                good,
                deployed,
                verified["proof"].clone(),
                verified["artifacts"].clone(),
            ],
        ),
        "CONTROL",
    );
    Ok(())
}

#[test]
fn a03_only_complete_answers_with_pure_well_typed_expressions_can_be_frozen() -> Result<()> {
    let f = Example::new(true)?;
    let valid = &f.answers[1];
    for (index, pattern, replacement) in [
        (0, "p < n;", "p <= n;"),
        (0, "p < n;", "authorize();"),
        (0, "p < n;", "p = n;"),
        (0, "p < n;", "p < n || token;"),
        (0, "p < n;", "p + n;"),
        (0, "p < n;", "p < n) || (true;"),
        (0, "p < n;", "p < n && 1;"),
        (0, "boolean", "any"),
        (1, "n - p;", "n < p;"),
        (1, "remaining", "changed"),
        (1, "n - p;", "n + token;"),
    ] {
        let mut answer = valid.clone();
        let content = &mut answer["changes"][index]["content"];
        let changed = content.as_str().unwrap().replace(pattern, replacement);
        assert_ne!(*content, changed);
        *content = changed.into();
        rejected(f.build(&answer), "SCOPE");
    }
    let mut answer = valid.clone();
    answer["changes"][1] = valid["changes"][0].clone();
    rejected(f.build(&answer), "SCOPE");
    answer["changes"][1]["file"] = "src/other.ts".into();
    rejected(f.build(&answer), "SCOPE");
    answer["unresolved"] = json!(["scope"]);
    rejected(f.build(&answer), "UNRESOLVED");
    assert!(f.git(&["for-each-ref", "refs/swdf/candidates"])?.is_empty());
    assert!(f.git(&["status", "--porcelain"])?.is_empty());
    Ok(())
}

#[test]
fn a18_a19_mutation_survival_bad_anchor_wrong_failure_and_unbuildable_expression_never_reduce_the_control_set()
-> Result<()> {
    let mut f = Example::new(false)?;
    let good = f.build(&f.answers[1])?;
    let defects = f.config["profile"]["defects"].clone();
    for (key, value, outcome) in [
        ("replacement", "p !== n", "SURVIVED"),
        ("anchor", "missing", "ERROR"),
        ("anchor", "return ", "ERROR"),
        ("replacement", "false", "ERROR"),
        ("replacement", "p <", "ERROR"),
    ] {
        f.config["profile"]["defects"] = defects.clone();
        f.config["profile"]["defects"]["bad-boundary"][key] = value.into();
        let review = f.service()?.verify(&f.order, &f.plan()?, &good)?;
        assert_eq!(review["failures"], json!([]));
        let mutations = review["proof"]["mutations"].as_array().unwrap();
        assert_eq!(mutations.len(), 2);
        let bad = mutations
            .iter()
            .find(|m| m["id"] == "bad-boundary")
            .unwrap();
        let other = mutations.iter().find(|m| m["id"] == "always-off").unwrap();
        assert_eq!(bad["outcome"], outcome);
        assert!(bad["detectedBy"].is_null());
        assert_eq!(other["outcome"], "KILLED");
        let record = &review["artifacts"][bad["artifact"].as_str().unwrap()];
        assert_eq!(record["outcome"], outcome);
        assert_eq!(
            review["proof"]["reports"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["result"],
            "FAIL"
        );
    }
    Ok(())
}

#[test]
fn r13_multi_file_plan_requires_per_file_cases_mutations_and_numeric_results() -> Result<()> {
    let f = Example::new(true)?;
    let plan = f.plan()?;
    let mut profile = f.config["profile"].clone();
    profile["modules"]["src/remaining.ts"]
        .as_object_mut()
        .unwrap()
        .remove("returnType");
    rejected(validate_plan(&f.order, &plan, &profile), "SCOPE");
    for kind in ["string", "boolean"] {
        profile["modules"]["src/remaining.ts"]["returnType"] = kind.into();
        rejected(validate_plan(&f.order, &plan, &profile), "SCOPE");
    }
    for (pointer, value) in [
        ("/cases/runtime/count-display/file", Value::Null),
        (
            "/cases/private-AC-3/none-left/file",
            json!("src/unknown.ts"),
        ),
        ("/cases/private-AC-3/none-left/args", json!([20])),
        ("/cases/private-AC-3/none-left/expected", json!(false)),
        ("/defects/includes-current/file", json!("src/pager.ts")),
        ("/defects/includes-current/file", Value::Null),
        ("/red/caseId", json!("missing")),
    ] {
        let mut profile = f.config["profile"].clone();
        *profile.pointer_mut(pointer).context("test pointer")? = value;
        rejected(validate_plan(&f.order, &f.plan()?, &profile), "PLAN");
    }
    Ok(())
}

#[test]
fn a07_a19_typescript_exports_have_no_host_globals_and_only_safe_results_cross_the_boundary()
-> Result<()> {
    let run = |body: &str| {
        runner::execute(&json!({
            "source":format!("export function check(n: number): boolean {{ {body} }}"),
            "calls":[{"method":"check","args":[4]}]
        }))
    };
    assert_eq!(
        run(
            "return typeof process === 'undefined' && typeof require === 'undefined' && typeof fetch === 'undefined';"
        )?,
        json!([true])
    );
    rejected(run("return n / 3;"), "OUTPUT");
    rejected(run("return undefined;"), "OUTPUT");
    rejected(run("return 9007199254740992;"), "OUTPUT");
    rejected(run("throw new Error('failed');"), "EXECUTION");
    rejected(
        runner::execute(
            &json!({"source":"export function loop() { while (true) {} }",
        "calls":[{"method":"loop","args":[]}], "limits":{"idle":1, "cpuSeconds":1, "memoryMiB":32}}),
        ),
        "TIMEOUT",
    );
    Ok(())
}

#[test]
fn a07_r19_pinned_images_network_model_and_limits_are_required_before_contacting_docker()
-> Result<()> {
    let mut f = Example::new(false)?;
    let runtime = json!({"agentImage":format!("agent@sha256:{}","a".repeat(64)),
        "runnerImage":format!("runner@sha256:{}","b".repeat(64)), "model":"fixture", "cap":10,"network":"c".repeat(64)});
    for (key, value, code) in [
        ("agentImage", "agent:latest", "IMAGE"),
        ("runnerImage", "runner:latest", "IMAGE"),
        ("network", "bridge", "MODEL"),
        ("model", "", "MODEL"),
    ] {
        f.config["runtime"] = runtime.clone();
        f.config["runtime"][key] = json!(value);
        rejected(Candidate::new(f.dir.path(), &f.config), code);
    }
    f.config["runtime"] = runtime;
    let limits = f.config["profile"]["limits"].clone();
    for key in ["idle", "cpuSeconds", "memoryMiB"] {
        f.config["profile"]["agentLimits"] = limits.clone();
        f.config["profile"]["agentLimits"][key] = 0.into();
        rejected(Candidate::new(f.dir.path(), &f.config), "LIMITS");
    }
    f.config["profile"]["agentLimits"] = limits;
    let service = Candidate::new(f.dir.path(), &f.config)?;
    for mode in ["qualification", "auto"] {
        let mut config = f.config.clone();
        config["mode"] = mode.into();
        rejected(Candidate::new(f.dir.path(), &config), "IMAGE");
        config["profile"]["staticImage"] = "checker:latest".into();
        rejected(Candidate::new(f.dir.path(), &config), "IMAGE");
        config["profile"]["staticImage"] = format!("checker@sha256:{}", "b".repeat(64)).into();
        Candidate::new(f.dir.path(), &config)?;
    }
    for budget in [
        json!({}),
        json!({"cap":0,"reservation":"a".repeat(64)}),
        json!({"cap":11,"reservation":"b".repeat(64)}),
    ] {
        rejected(
            service.build(&f.order, &f.plan()?, 1, &Value::Null, &json!([]), &budget),
            "BUDGET",
        );
    }
    Ok(())
}
