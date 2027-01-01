use super::*;
use std::{fs, thread};
use tempfile::{TempDir, tempdir};

const WRITES: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];

fn ready() -> Result<(TempDir, Factory, Job)> {
    let dir = tempdir()?;
    next_input(dir.path())?;
    let factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    factory.build(&mut job, &[checks::answer(&pager::good_expression())])?;
    factory.verify(&mut job)?;
    assert_eq!(job.phase, Phase::Publishing);
    Ok((dir, factory, job))
}

#[test]
fn i01_i03_ordered_bytes_are_never_truncated() {
    let contents = ["規則".as_bytes(), "例".as_bytes(), b"{}"];
    let joined = profile::join(&contents, 13).unwrap();
    assert_eq!(joined.len(), 13);
    assert_eq!(
        profile::digest(&joined),
        "b92acf77cbe331cf22f643f5fbecaed72c580d9642566551f311df3f43ab4bd1"
    );
    assert!(profile::join(&contents, 12).is_err());
    let reversed = profile::join(&[contents[1], contents[0], contents[2]], 13).unwrap();
    assert_eq!(
        profile::digest(&reversed),
        "c9c96d5f345bedc2f780f8741a4a2b305a1e3a5c030821059e8e5cb7ed2d4f19"
    );
    assert!(profile::join(&[contents[0], b"", contents[2]], 13).is_err());
}

#[test]
fn d01_competing_submissions_keep_one_history_and_preserve_the_observation() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().to_owned();
    let competing = thread::spawn(move || run(&path, &demo_answers()));
    let result = run(dir.path(), &demo_answers())?;
    assert_eq!(result, competing.join().unwrap()?);
    assert_eq!(result["phase"], "MERGED");
    assert_eq!(result["reserved"], 10);
    assert_eq!(result["trials"][0]["failures"], 21);
    assert_eq!(result["trials"][1]["failures"], 0);
    assert_eq!(result["mockSends"], json!(WRITES));
    let h = &result["trials"][1]["candidate"];
    assert_eq!(
        result["merge"]["parents"],
        json!([result["base"], h["head"]])
    );
    assert_eq!(result["merge"]["tree"], h["tree"]);
    assert_eq!(result["outcome"], "WAIT");
    assert_eq!(
        follow_up(dir.path(), 99, 0, true)?["outcome"],
        "NO_EXPANSION"
    );
    let met = follow_up(dir.path(), 100, 0, true)?;
    assert_eq!(met["outcome"], "OBSERVED");
    assert_eq!(follow_up(dir.path(), 100, 0, true)?, met);
    assert_eq!(run(dir.path(), &demo_answers())?, met);
    assert_eq!(follow_up(dir.path(), 100, 1, true)?["outcome"], "REVIEW");
    let missed = follow_up(dir.path(), 100, 0, false)?;
    assert_eq!(missed["outcome"], "SUSPENDED");
    assert_eq!(missed["merge"], result["merge"]);
    assert_eq!(run(dir.path(), &demo_answers())?, missed);
    Ok(())
}

#[test]
fn i05_reserved_input_cannot_be_replaced_and_old_owner_cannot_advance() -> Result<()> {
    let dir = tempdir()?;
    let first = next_input(dir.path())?;
    assert_eq!(
        profile::digest(&first),
        "c6696270aa346b63803dd3181fde9d91cac574489e965dfbf0e1c096bbdb255a"
    );
    assert_eq!(first, next_input(dir.path())?);
    let factory = Factory::open(dir.path())?;
    let mut old = factory.ledger.load()?;
    let mut winner = factory.ledger.load()?;
    factory.ledger.record(&mut winner, START, "TAKEOVER")?;
    assert!(factory.build(&mut old, &demo_answers()).is_err());
    assert!(!factory.ledger.load()?.trials[0].launched);
    winner.trials[0].input.push('0');
    assert!(factory.build(&mut winner, &demo_answers()).is_err());
    assert_eq!(factory.ledger.load()?.cost(), 5);
    assert!(!factory.ledger.load()?.trials[0].launched);
    Ok(())
}

#[test]
fn d04_d08_restart_after_each_write_matches_the_uninterrupted_run() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    for (i, phase) in [
        Phase::Publishing,
        Phase::Publishing,
        Phase::Published,
        Phase::Merged,
    ]
    .into_iter()
    .enumerate()
    {
        factory.publish(&mut job)?;
        drop(factory);
        factory = Factory::open(dir.path())?;
        job = factory.ledger.load()?;
        assert!(factory.poll(&mut job, false)?);
        assert_eq!(job.phase, phase);
        assert_eq!(
            factory.ledger.summary(&job, START)?["mockSends"],
            json!(WRITES[..=i])
        );
    }
    let control = tempdir()?;
    let direct = run(control.path(), &[checks::answer(&pager::good_expression())])?;
    let recovered = factory.ledger.summary(&job, START)?;
    for key in [
        "trials",
        "base",
        "receipt",
        "operations",
        "reserved",
        "mockSends",
        "merge",
        "phase",
        "outcome",
    ] {
        assert_eq!(direct[key], recovered[key], "{key}");
    }
    Ok(())
}

#[test]
fn d03_d09_no_new_send_or_poll_budget_after_crash_between_claim_and_send() -> Result<()> {
    let (dir, factory, mut job) = ready()?;
    factory.claim(&mut job)?;
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "UNKNOWN");
    assert_eq!(state["mockSends"], json!([]));
    assert_eq!(
        state["operations"][0]["polls"],
        json!([START, START + 5, START + 30, START + 120])
    );
    assert_eq!(state, run(dir.path(), &demo_answers())?);
    let read = reconcile(dir.path())?;
    assert_eq!(read["phase"], "UNKNOWN");
    assert_eq!(read["mockSends"], json!([]));
    assert_eq!(state["operations"], read["operations"]);
    Ok(())
}

#[test]
fn d05_late_merge_after_expiry_remains_a_fact() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    for _ in 0..3 {
        factory.publish(&mut job)?;
        factory.poll(&mut job, false)?;
    }
    factory.publish(&mut job)?;
    factory.now = EXPIRY;
    factory.poll(&mut job, false)?;
    assert_eq!(job.phase, Phase::Merged);
    assert_eq!(job.outcome(EXPIRY), Some(observation::Outcome::Wait));
    assert!(factory.authorize(&job).is_err());
    Ok(())
}

#[test]
fn missing_merge_object_cannot_be_rebuilt_by_a_read() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    for _ in 0..3 {
        factory.publish(&mut job)?;
        factory.poll(&mut job, false)?;
    }
    factory.publish(&mut job)?;
    let m = factory.product.tip()?;
    let object = dir
        .path()
        .join("product.git/objects")
        .join(&m[..2])
        .join(&m[2..]);
    fs::remove_file(&object)?;
    factory.poll(&mut job, false)?;
    assert_eq!(job.phase, Phase::Unknown);
    assert!(job.merge.is_none() && !object.exists());
    Ok(())
}

#[test]
fn a13_readback_distinguishes_denial_conflict_and_absence() -> Result<()> {
    for (result, phase) in [
        (json!({"denied":true}), Phase::Held),
        (json!({"repo":102}), Phase::Incident),
    ] {
        let (_dir, mut factory, mut job) = ready()?;
        factory.claim(&mut job)?;
        factory.ledger.send(job.pending().unwrap(), &result)?;
        factory.poll(&mut job, false)?;
        assert_eq!(job.phase, phase);
        assert!(factory.publish(&mut job).is_err());
        assert_eq!(job.operations.len(), 1);
    }
    Ok(())
}

#[test]
fn a04_repair_uses_new_attempt_without_disclosing_private_inputs() -> Result<()> {
    let dir = tempdir()?;
    let first = run(dir.path(), &demo_answers()[..1])?;
    assert_eq!(first["phase"], "BUILD");
    let payload = next_input(dir.path())?;
    let data = contract::parse(payload.rsplit(|b| *b == b'\n').next().unwrap())?;
    assert_eq!(data.as_object().unwrap().len(), 6);
    assert_eq!(data["attempt"], 2);
    assert_eq!(data["previous"]["feedback"][0]["id"], "AC-1");
    for secret in [
        "private-",
        "last-twenty",
        "single",
        "outside-",
        "receipt",
        "signature",
    ] {
        assert!(!data.to_string().contains(secret));
    }
    assert_eq!(first["mockSends"], json!([]));
    let done = run(dir.path(), &demo_answers())?;
    assert_eq!(done["phase"], "MERGED");
    assert_eq!(done["trials"][1]["inputDigest"], profile::digest(&payload));
    Ok(())
}

#[test]
fn a05_repeated_candidate_and_outside_regression_cannot_publish() -> Result<()> {
    for (answers, reason, count) in [
        (vec![checks::answer(checks::BAD); 3], "REPEATED", 2),
        (vec![checks::answer("p < n")], "OUTSIDE_CHANGE", 1),
        (
            vec![json!({"changes":[],"criteria":[],"unresolved":["仕様が未確定"]})],
            "UNRESOLVED",
            1,
        ),
        (
            vec![
                checks::answer("p <= n && !(p === 1 && n === 1)"),
                checks::answer(checks::BAD),
                checks::answer("p <= n && !(p === 3 && n === 3)"),
            ],
            "BUDGET",
            3,
        ),
    ] {
        let dir = tempdir()?;
        let result = run(dir.path(), &answers)?;
        assert_eq!(result["phase"], "HELD");
        assert_eq!(result["reason"], reason);
        assert_eq!(result["trials"].as_array().unwrap().len(), count);
        assert_eq!(result["mockSends"], json!([]));
        assert_eq!(result, run(dir.path(), &demo_answers())?);
    }
    Ok(())
}

#[test]
fn a06_untrusted_answer_never_changes_fixed_source_or_asserts_success() {
    let mut answer = checks::answer(&pager::good_expression());
    answer["proof"] = json!({"verified":true});
    assert!(checks::expression(&answer).is_err());
    let mut answer = checks::answer(&pager::good_expression());
    answer["changes"][0]["content"] = json!("export function canNext(){return true;}");
    assert!(checks::expression(&answer).is_err());
}

#[test]
fn a07_a14_missing_vault_wrong_key_and_expiry_forbid_claim() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    factory.now = EXPIRY;
    assert!(factory.claim(&mut job).is_err());
    factory.now = START;
    let receipt = job.receipt.take().unwrap();
    job.receipt = Some(profile::sign(&receipt["data"], "maintainer"));
    assert!(factory.claim(&mut job).is_err());
    job.receipt = Some(receipt);
    factory.ledger.vault.execute("DELETE FROM evidence", [])?;
    assert!(factory.claim(&mut job).is_err());
    assert!(job.operations.is_empty());
    Ok(())
}

#[test]
fn revised_order_cannot_reuse_an_old_approval_or_a_different_oracle() -> Result<()> {
    let revision = contract::parse(include_bytes!(
        "../../verification/fixtures/pager-revision.json"
    ))?;
    let old = contract::parse(include_bytes!("../../verification/fixtures/example.json"))?;
    assert_ne!(hash(&revision["order"]), old["plan"]["orderDigest"]);
    for (path, value) in [
        ("/order/workId", json!("PAGER-17")),
        ("/plan/domain/max", json!(20)),
        ("/plan/publicCases/0/expected", json!(true)),
        ("/plan/runtime/1/expected", json!(3)),
        ("/plan/mutations/bad-boundary/caseId", json!("last-twenty")),
    ] {
        let mut changed = revision.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(profile::validate_revision(&changed).is_err(), "{path}");
    }
    let data = Profile::new(old["order"]["base"].as_str().unwrap())?.request;
    let mut previous = data.clone();
    previous["order"] = old["order"].clone();
    previous["plan"] = old["plan"].clone();
    previous["plan"]["inputs"] = data["plan"]["inputs"].clone();
    previous["plan"]["policyDigest"] = json!(contract::policy_digest(&previous["plan"]));
    let mut envelope = profile::sign(&previous, "maintainer");
    contract::verify_approval(
        &envelope,
        profile::mock_key("maintainer").public_key().as_ref(),
    )?;
    envelope["data"] = data;
    assert!(
        contract::verify_approval(
            &envelope,
            profile::mock_key("maintainer").public_key().as_ref()
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn a09_restart_at_each_unconfirmed_write_resumes_after_that_write() -> Result<()> {
    for i in 0..4 {
        let (dir, mut factory, mut job) = ready()?;
        for _ in 0..i {
            factory.publish(&mut job)?;
            factory.poll(&mut job, false)?;
        }
        factory.publish(&mut job)?;
        drop(factory);
        let state = run(dir.path(), &demo_answers())?;
        assert_eq!(state["phase"], "MERGED");
        assert_eq!(state["mockSends"], json!(WRITES));
        assert_eq!(state["reserved"], 5);
        assert_eq!(state["operations"][i]["polls"], json!([START]));
    }
    Ok(())
}

#[test]
fn conflicting_remote_result_blocks_the_next_operation() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    factory.publish(&mut job)?;
    factory.poll(&mut job, false)?;
    factory
        .ledger
        .remote
        .execute("UPDATE sends SET result=?", [b"{}".to_vec()])?;
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "INCIDENT");
    assert_eq!(state["mockSends"], json!(["createRef"]));
    Ok(())
}

#[test]
fn missing_evidence_blocks_success_and_observation_without_changing_history() -> Result<()> {
    let dir = tempdir()?;
    let expected = run(dir.path(), &demo_answers())?;
    assert_eq!(inspect(dir.path())?, expected);
    let factory = Factory::open(dir.path())?;
    factory.ledger.vault.execute("DELETE FROM evidence", [])?;
    drop(factory);
    assert!(inspect(dir.path()).is_err());
    assert!(run(dir.path(), &demo_answers()).is_err());
    assert!(follow_up(dir.path(), 100, 0, true).is_err());
    let saved = Factory::open(dir.path())?.ledger.load()?;
    assert_eq!(saved.phase, Phase::Merged);
    assert_eq!(saved.version, expected["auditRef"].as_u64().unwrap());
    Ok(())
}

#[test]
fn observation_cannot_target_another_merge() -> Result<()> {
    let dir = tempdir()?;
    run(dir.path(), &demo_answers())?;
    let factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    job.observation.as_mut().unwrap().merge = factory.profile.base.clone();
    factory.ledger.record(&mut job, START, "TAKEOVER")?;
    drop(factory);
    assert!(follow_up(dir.path(), 100, 0, true).is_err());
    assert!(Factory::open(dir.path())?.ledger.load()?.reports.is_empty());
    Ok(())
}
