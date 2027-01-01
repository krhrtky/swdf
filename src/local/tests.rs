use super::*;
use std::{fs, thread};
use tempfile::{TempDir, tempdir};

mod a59;

const WRITES: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];

fn assert_observation(dir: &Path, phase: &str, live: bool) -> Result<()> {
    let job = Factory::open(dir)?.ledger.load()?;
    let model = &job.application;
    assert_eq!(model.phase.json(), phase);
    assert_eq!(model.observed.json(), job.trials.len());
    assert_eq!(model.live.json(), live);
    assert_eq!(model.confirmed.json(), json!(WRITES));
    Ok(())
}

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
    assert_observation(dir.path(), "INCONCLUSIVE", true)?;
    let met = follow_up(dir.path(), 100, 0, true)?;
    assert_eq!(met["outcome"], "OBSERVED");
    assert_observation(dir.path(), "OBSERVED", true)?;
    assert_eq!(follow_up(dir.path(), 100, 0, true)?, met);
    assert_eq!(run(dir.path(), &demo_answers())?, met);
    assert_eq!(follow_up(dir.path(), 100, 1, true)?["outcome"], "REVIEW");
    assert_observation(dir.path(), "REVIEW", true)?;
    let missed = follow_up(dir.path(), 100, 0, false)?;
    assert_eq!(missed["outcome"], "SUSPENDED");
    assert_eq!(missed["merge"], result["merge"]);
    assert_eq!(run(dir.path(), &demo_answers())?, missed);
    assert_observation(dir.path(), "REVIEW", false)?;
    Ok(())
}

#[test]
fn r22_first_miss_records_the_effect_and_revocation_together() -> Result<()> {
    let dir = tempdir()?;
    let merged = run(dir.path(), &demo_answers())?;
    let missed = follow_up(dir.path(), 100, 0, false)?;
    assert_eq!(missed["outcome"], "SUSPENDED");
    assert_eq!(missed["merge"], merged["merge"]);
    assert_eq!(missed["mockSends"], json!(WRITES));
    assert_observation(dir.path(), "UNMET", false)?;
    let later = follow_up(dir.path(), 100, 0, true)?;
    assert_eq!(later["auditRef"], missed["auditRef"].as_u64().unwrap() + 1);
    assert_eq!(later["outcome"], "SUSPENDED");
    assert_eq!(later["operations"], missed["operations"]);
    assert_observation(dir.path(), "UNMET", false)
}

#[test]
fn r22_confirmed_shortfall_after_an_inconclusive_sample_keeps_the_merge() -> Result<()> {
    let dir = tempdir()?;
    let merged = run(dir.path(), &demo_answers())?;
    follow_up(dir.path(), 99, 0, true)?;
    let shortfall = follow_up(dir.path(), 100, 1, true)?;
    assert_eq!(shortfall["outcome"], "REEVALUATE");
    assert_eq!(shortfall["merge"], merged["merge"]);
    assert_observation(dir.path(), "UNMET", true)?;
    assert_eq!(follow_up(dir.path(), 100, 0, true)?["outcome"], "REVIEW");
    assert_observation(dir.path(), "REVIEW", true)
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
    let (dir, mut factory, mut job) = ready()?;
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
fn d09_replay_ignores_a_late_result_until_it_is_polled() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    factory.claim(&mut job)?;
    drop(factory);
    let unknown = run(dir.path(), &demo_answers())?;
    let factory = Factory::open(dir.path())?;
    let before = factory.ledger.load()?;
    assert_eq!(before.phase, Phase::Unknown);
    assert_eq!(before.application.remote.json(), "NONE");
    assert_eq!(before.application.sent.json(), json!([]));
    factory
        .ledger
        .send(before.pending().unwrap(), &json!({"denied":true}))?;
    let after = factory.ledger.load()?;
    assert_eq!(after.version, before.version);
    assert_eq!(after.application, before.application);
    drop(factory);

    let denied = reconcile(dir.path())?;
    assert_eq!(denied["phase"], "HELD");
    assert_eq!(denied["reason"], "DENIED");
    assert_eq!(denied["operations"], unknown["operations"]);
    let restored = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(restored.stage.json(), "HELD");
    assert_eq!(restored.remote.json(), "DENIED");
    assert_eq!(restored.sent.json(), json!(["createRef"]));
    assert_eq!(restored.confirmed.json(), json!([]));
    Ok(())
}

#[test]
fn a13_a_different_body_after_claim_is_an_incident_without_proof_of_send() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    factory.claim(&mut job)?;
    factory.ledger.remote.execute(
        "INSERT INTO sends VALUES ('createRef', ?, ?)",
        rusqlite::params!["0".repeat(64), b"{}".to_vec()],
    )?;
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "INCIDENT");
    assert_eq!(state["reason"], "REMOTE_CONFLICT");
    assert_eq!(state["operations"][0]["polls"], json!([START]));
    assert_eq!(state["mockSends"], json!(["createRef"]));
    assert_eq!(state, run(dir.path(), &demo_answers())?);
    assert!(reconcile(dir.path()).is_err());

    let saved = Factory::open(dir.path())?.ledger.load()?;
    assert_eq!(saved.phase, Phase::Incident);
    assert_eq!(saved.application.stage.json(), "INCIDENT");
    assert_eq!(saved.application.remote.json(), "CONFLICT");
    assert!(!saved.application.live.truth());
    assert_eq!(saved.application.issued.json(), json!(["createRef"]));
    assert_eq!(saved.application.sent.json(), json!([]));
    assert_eq!(saved.application.confirmed.json(), json!([]));
    Ok(())
}

#[test]
fn r11_restart_before_the_first_poll_keeps_the_first_unknown_time() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    factory.claim(&mut job)?;
    job.phase = Phase::Unknown;
    factory.ledger.record(&mut job, START + 3, "TAKEOVER")?;
    factory.ledger.record(&mut job, START + 13, "TAKEOVER")?;
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "UNKNOWN");
    assert_eq!(state["mockSends"], json!([]));
    assert_eq!(state["operations"][0]["origin"], START + 3);
    assert_eq!(
        state["operations"][0]["polls"],
        json!([START + 13, START + 13, START + 33, START + 123])
    );
    Ok(())
}

#[test]
fn r14_an_approved_plan_cannot_mask_changed_inputs_at_claim_or_send() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    factory.profile.revision["plan"]["observation"]["durationSeconds"] = json!(1);
    assert!(factory.claim(&mut job).is_err());
    assert!(factory.ledger.load()?.operations.is_empty());
    let (_second, mut factory, mut job) = ready()?;
    let claim = factory.claim(&mut job)?;
    factory.profile.revision["plan"]["observation"]["durationSeconds"] = json!(1);
    factory.transmit(claim)?;
    assert_eq!(job.phase, Phase::Unknown);
    assert_eq!(job.stopped.as_deref(), Some("STALE"));
    assert_eq!(factory.ledger.summary(&job, START)?["mockSends"], json!([]));
    Ok(())
}

#[test]
fn a14_claimed_operation_cannot_use_evidence_lost_before_send() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    let claim = factory.claim(&mut job)?;
    factory.ledger.vault.execute("DELETE FROM evidence", [])?;
    factory.transmit(claim)?;
    assert_eq!(job.phase, Phase::Unknown);
    assert_eq!(job.stopped.as_deref(), Some("MISSING_EVIDENCE"));
    assert_eq!(job.pending().unwrap().kind, "createRef");
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "UNKNOWN");
    assert_eq!(state["operations"].as_array().unwrap().len(), 1);
    assert_eq!(state["operations"][0]["polls"].as_array().unwrap().len(), 4);
    assert_eq!(state["mockSends"], json!([]));

    let factory = Factory::open(dir.path())?;
    factory
        .ledger
        .send(job.pending().unwrap(), &json!({"denied":true}))?;
    drop(factory);
    let incident = reconcile(dir.path())?;
    assert_eq!(incident["phase"], "INCIDENT");
    assert_eq!(incident["reason"], "REMOTE_CONFLICT");
    assert_eq!(incident["operations"], state["operations"]);
    let restored = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(restored.stage.json(), "INCIDENT");
    assert_eq!(restored.sent.json(), json!([]));
    Ok(())
}

#[test]
fn a10_previous_owner_cannot_send_after_a_claim_is_taken_over() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    let claim = factory.claim(&mut job)?;
    let mut successor = factory.ledger.load()?;
    factory.ledger.record(&mut successor, START, "TAKEOVER")?;
    assert!(factory.transmit(claim).is_err());
    let saved = factory.ledger.load()?;
    assert_eq!(saved.generation, successor.generation);
    assert_eq!(
        factory.ledger.summary(&saved, START)?["mockSends"],
        json!([])
    );
    Ok(())
}

#[test]
fn a08_status_must_still_match_after_the_merge_is_claimed() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    for _ in 0..3 {
        factory.publish(&mut job)?;
        factory.poll(&mut job, false)?;
    }
    let claim = factory.claim(&mut job)?;
    factory.ledger.remote.execute(
        "UPDATE sends SET result=? WHERE kind='publishStatus'",
        [b"{}".to_vec()],
    )?;
    factory.transmit(claim)?;
    assert_eq!(job.phase, Phase::Incident);
    assert_eq!(job.stopped.as_deref(), Some("REMOTE_CONFLICT"));
    assert_eq!(job.pending().unwrap().kind, "merge");
    let restored = factory.ledger.load()?;
    assert_eq!(restored.phase, Phase::Incident);
    assert_eq!(restored.application.stage.json(), "INCIDENT");
    assert!(!restored.application.live.truth());
    assert_eq!(restored.application.issued.json(), json!(WRITES));
    assert_eq!(restored.application.sent.json(), json!(WRITES[..3]));
    assert_eq!(restored.application.confirmed.json(), json!(WRITES[..3]));
    assert_eq!(factory.product.tip()?, factory.profile.base);
    assert_eq!(
        factory.ledger.summary(&job, START)?["mockSends"],
        json!(WRITES[..3])
    );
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
fn r03_repair_requires_the_recorded_candidate_and_its_failed_checks() -> Result<()> {
    let dir = tempdir()?;
    next_input(dir.path())?;
    let factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    factory.build(&mut job, &demo_answers()[..1])?;
    let (binding, source) = factory.binding(&job)?;
    let verdict = factory.profile.verify_candidate(&source)?;
    assert!(verdict.repairable && !verdict.failures.is_empty());
    job.trials[0].evidence = Some(factory.ledger.archive(&binding, &verdict.evidence)?);
    job.trials[0].failures = verdict.failures;

    let reference = dir
        .path()
        .join("product.git/refs/swdf")
        .join(factory.profile.key())
        .join("1");
    let original = fs::read(&reference)?;
    fs::write(&reference, &factory.profile.base)?;
    assert_eq!(
        factory.reserve(&mut job).unwrap_err().to_string(),
        "IMMUTABLE_REF"
    );
    fs::write(&reference, original)?;
    factory.ledger.vault.execute("DELETE FROM evidence", [])?;
    assert_eq!(
        factory.reserve(&mut job).unwrap_err().to_string(),
        "MISSING_EVIDENCE"
    );
    let saved = factory.ledger.load()?;
    assert_eq!(saved.trials.len(), 1);
    assert_eq!(saved.cost(), CAP);
    assert!(saved.operations.is_empty());
    Ok(())
}

#[test]
fn r03_expiry_before_repair_cannot_reserve_another_trial() -> Result<()> {
    let dir = tempdir()?;
    next_input(dir.path())?;
    let mut factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    factory.build(&mut job, &demo_answers()[..1])?;
    let version = job.version;
    factory.now = EXPIRY;
    assert_eq!(
        factory.reserve(&mut job).unwrap_err().to_string(),
        "EXPIRED"
    );
    let saved = factory.ledger.load()?;
    assert_eq!(saved.version, version);
    assert_eq!(saved.trials.len(), 1);
    assert_eq!(saved.cost(), CAP);
    assert!(saved.operations.is_empty());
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
fn approved_candidate_requires_the_launched_answer_input_cost_and_pinned_ref() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    for (key, value) in [
        ("launched", json!(false)),
        ("answer", checks::answer(checks::BAD)),
        ("answer", Value::Null),
        ("input", json!("replaced")),
        ("cost", json!(0)),
    ] {
        let mut altered = json!(job);
        altered["trials"][0][key] = value;
        let mut altered: Job = serde_json::from_value(altered)?;
        assert!(factory.claim(&mut altered).is_err(), "{key}");
        assert!(altered.operations.is_empty());
    }
    let reference = dir
        .path()
        .join("product.git/refs/swdf")
        .join(factory.profile.key())
        .join("1");
    fs::remove_file(reference)?;
    assert!(factory.claim(&mut job).is_err());
    assert!(job.operations.is_empty());
    assert_eq!(factory.ledger.summary(&job, START)?["mockSends"], json!([]));
    Ok(())
}

#[test]
fn recovery_cannot_freeze_a_substitute_for_the_recorded_answer() -> Result<()> {
    let dir = tempdir()?;
    next_input(dir.path())?;
    let factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    job.trials[0].launched = true;
    factory.ledger.record(&mut job, START, "LAUNCH")?;
    job.trials[0].answer = Some(checks::answer(checks::BAD));
    factory.ledger.record(&mut job, START, "ANSWER")?;
    job.trials[0].answer = Some(checks::answer(&pager::good_expression()));
    factory.ledger.record(&mut job, START, "TAKEOVER")?;
    drop(factory);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "INCIDENT");
    assert_eq!(state["reason"], "ANSWER_MISMATCH");
    let restored = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(restored.stage.json(), "INCIDENT");
    assert!(!restored.live.truth());
    assert!(state["trials"][0]["candidate"].is_null());
    assert_eq!(state["mockSends"], json!([]));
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
    let restored = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(restored.stage.json(), "INCIDENT");
    assert!(!restored.live.truth());
    assert_eq!(restored.sent.json(), json!(["createRef"]));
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

#[test]
fn application_rejects_a_write_even_if_the_operational_phase_still_allows_it() -> Result<()> {
    let (_dir, mut factory, mut job) = ready()?;
    job.application = job.application.revoke().pop().context("REVOKE")?;
    assert_eq!(job.phase, Phase::Publishing);
    assert!(factory.publish(&mut job).is_err());
    assert!(factory.ledger.load()?.operations.is_empty());
    assert_eq!(factory.ledger.summary(&job, START)?["mockSends"], json!([]));
    Ok(())
}

#[test]
fn application_restores_the_trial_and_all_operations_from_the_audit_log() -> Result<()> {
    let dir = tempdir()?;
    run(dir.path(), &demo_answers()[..1])?;
    let reserved = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(reserved.phase.json(), "CHECKING");
    assert_eq!(reserved.attempt.json(), 2);
    assert_eq!(reserved.launches.json(), json!([1]));
    assert_eq!(reserved.failed_trees.json(), json!({"#set":[1]}));
    run(dir.path(), &demo_answers())?;
    let merged = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(merged.phase.json(), "MERGED");
    assert_eq!(merged.launches.json(), json!([1, 2]));
    assert_eq!(merged.evidence.json()["binding"]["trial"], 2);
    assert_eq!(merged.issued.json(), json!(WRITES));
    assert_eq!(merged.sent.json(), json!(WRITES));
    assert_eq!(merged.confirmed.json(), json!(WRITES));
    follow_up(dir.path(), 100, 0, true)?;
    let observed = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(observed.phase.json(), "OBSERVED");
    assert!(merged.step().contains(&observed));
    Ok(())
}

#[test]
fn application_rejects_a_skipped_launch_even_when_all_versions_are_present() -> Result<()> {
    let (dir, factory, _) = ready()?;
    drop(factory);
    let db = rusqlite::Connection::open(dir.path().join("ledger.db"))?;
    assert_eq!(
        db.execute("UPDATE audit SET event='WAIT_CI' WHERE event='LAUNCH'", [])?,
        1
    );
    let error = run(dir.path(), &demo_answers()).unwrap_err();
    assert!(error.to_string().contains("APPLICATION_HISTORY"), "{error}");
    let remote = rusqlite::Connection::open(dir.path().join("github.db"))?;
    assert_eq!(
        remote.query_row("SELECT count(*) FROM sends", [], |row| row.get::<_, u64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn application_cannot_reserve_again_after_launch_without_a_candidate() -> Result<()> {
    let dir = tempdir()?;
    next_input(dir.path())?;
    let factory = Factory::open(dir.path())?;
    let mut job = factory.ledger.load()?;
    job.trials[0].launched = true;
    factory.ledger.record(&mut job, START, "LAUNCH")?;
    job.trials.push(Trial {
        cost: CAP,
        input: profile::digest(&factory.input(&job, 2)?),
        ..Default::default()
    });
    let error = factory
        .ledger
        .record(&mut job, START, "RESERVE")
        .unwrap_err();
    assert_eq!(error.to_string(), "UNFINISHED_TRIAL");
    let launched = job.application;
    drop(factory);
    let final_state = run(dir.path(), &demo_answers())?;
    assert_eq!(final_state["phase"], "HELD");
    assert_eq!(final_state["reason"], "NO_ANSWER");
    assert_eq!(final_state["reserved"], CAP);
    assert_eq!(final_state["mockSends"], json!([]));
    assert_eq!(final_state, run(dir.path(), &demo_answers())?);
    let state = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(state.launches.json(), json!([1]));
    assert!(launched.step().contains(&state));
    assert!(launched.step().iter().all(|s| s.phase.json() != "READY"));
    Ok(())
}

#[test]
fn third_distinct_change_can_pass_using_the_original_reply_symbols() -> Result<()> {
    let dir = tempdir()?;
    let answers = [
        checks::answer("p <= n && !(p === 1 && n === 1)"),
        checks::answer(checks::BAD),
        checks::answer(&pager::good_expression()),
    ];
    let summary = run(dir.path(), &answers)?;
    assert_eq!(summary["phase"], "MERGED");
    assert_eq!(summary["mockSends"], json!(WRITES));
    let state = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(state.attempt.json(), 3);
    assert!(state.replies().elements().contains(&state.answer));
    assert_eq!(
        state.evidence.json()["binding"]["tree"],
        state.answer.json()["content"]
    );
    Ok(())
}

#[test]
fn application_recovers_a_send_without_a_sent_row_only_for_an_unchanged_claim() -> Result<()> {
    let (dir, mut factory, mut job) = ready()?;
    factory.publish(&mut job)?;
    drop(factory);
    let db = rusqlite::Connection::open(dir.path().join("ledger.db"))?;
    assert_eq!(db.execute("DELETE FROM audit WHERE event='SENT'", [])?, 1);
    let state = run(dir.path(), &demo_answers())?;
    assert_eq!(state["phase"], "MERGED");
    assert_eq!(state["mockSends"], json!(WRITES));
    let restored = Factory::open(dir.path())?.ledger.load()?.application;
    assert_eq!(restored.sent.json(), json!(WRITES));
    assert_eq!(restored.confirmed.json(), json!(WRITES));
    assert_eq!(inspect(dir.path())?, state);

    let (version, bytes): (u64, Vec<u8>) = db.query_row(
        "SELECT version,state FROM audit WHERE event='TAKEOVER' ORDER BY version DESC LIMIT 1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (field, value) in [
        ("body", json!("0".repeat(64))),
        ("kind", json!("createPR")),
        ("claimed_at", json!(START + 1)),
    ] {
        let mut altered: Value = serde_json::from_slice(&bytes)?;
        assert_ne!(altered["operations"][0][field], value);
        altered["operations"][0][field] = value;
        assert_eq!(
            db.execute(
                "UPDATE audit SET state=? WHERE version=?",
                rusqlite::params![serde_json::to_vec(&altered)?, version],
            )?,
            1
        );
        let error = inspect(dir.path()).unwrap_err();
        assert_eq!(error.to_string(), "OPERATION_HISTORY TAKEOVER", "{field}");
    }
    Ok(())
}
