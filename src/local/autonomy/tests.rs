use super::*;
use rusqlite::Connection;
use tempfile::{TempDir, tempdir};
fn lab(updates: Value) -> Result<TempDir> {
    let mut settings = contract::parse(include_bytes!("../../../spec/autonomy.example.json"))?;
    for (key, value) in updates.as_object().unwrap() {
        settings[key] = value.clone();
    }
    let root = tempdir()?;
    setup(
        root.path(),
        serde_json::from_value(settings)?,
        Clock::Fixed(START),
    )?;
    Ok(root)
}

fn step(dir: &TempDir, offset: u64) -> Result<Value> {
    tick(dir.path(), Clock::Fixed(START + offset))
}

fn simulate(dir: &TempDir, sim: Value) -> Result<()> {
    Ok(fs::write(
        dir.path().join("simulation.json"),
        serde_json::to_vec(&sim)?,
    )?)
}

fn first(state: &Value) -> &Value {
    &state["orders"][0]["job"]
}

#[test]
fn a40_a41_replaced_or_expired_authority_cannot_be_restored() -> Result<()> {
    let dir = lab(json!({}))?;
    let path = dir.path().join("delegation.json");
    let mut doc = read_json(&path)?;
    let bytes = fs::read(&path)?;
    doc["data"]["settings"]["repo"] = json!(321);
    fs::write(&path, serde_json::to_vec(&doc)?)?;
    let rejected = step(&dir, 0)?;
    assert_eq!(rejected["reason"], "DELEGATION_CHANGED");
    fs::write(path, bytes)?;
    assert_eq!(step(&dir, 1)?["count"], 0);
    let expired = lab(json!({"ttl_seconds":5}))?;
    assert_eq!(step(&expired, 5)?["reason"], "DELEGATION_EXPIRED");
    for invalid in [
        json!({"target":"dev"}),
        json!({"mode":"auto"}),
        json!({"profiles":[]}),
        json!({"generation":0}),
    ] {
        assert!(lab(invalid).is_err());
    }
    Ok(())
}

#[test]
fn a42_stalled_or_missed_schedule_survives_restart() -> Result<()> {
    let dir = lab(json!({"max_delay_seconds":5}))?;
    assert_eq!(step(&dir, 5)?["reason"], "MISSED_SLOT");
    assert_eq!(step(&dir, 6)?["count"], 0);
    let dir = lab(json!({"timeout_seconds":5}))?;
    let db = Store::open(dir.path())?;
    let settings = serde_json::from_value(db.sealed()?["data"]["settings"].clone())?;
    db.start(START, &settings)?;
    db.watchdog(START + 5, 30)?;
    assert_eq!(step(&dir, 6)?["reason"], "SLOT_EXPIRED");
    assert_eq!(db.usage()?, (0, 0, 0));
    Ok(())
}

#[test]
fn a48_exact_reservation_is_not_debited_again_and_shortfall_stops_selection() -> Result<()> {
    let short = lab(json!({"budget":14}))?;
    let held = step(&short, 0)?;
    assert_eq!(held["decision"], "HELD");
    assert_eq!(held["count"], 0);
    let enough = lab(json!({"budget":15}))?;
    let done = step(&enough, 0)?;
    assert_eq!(done["decision"], "OBSERVED", "{done}");
    let second = step(&enough, 1)?;
    assert_eq!(second["decision"], "HELD");
    assert_eq!(second["reserved"], 15);
    assert_eq!(second["spent"], 5);
    assert_eq!(second["orders"], done["orders"]);
    Ok(())
}

#[test]
fn a49_waits_for_matching_ci_and_rejects_timeout_or_replacement() -> Result<()> {
    for (after, changed, reason) in [
        (5, false, None),
        (10, false, Some("CI_TIMEOUT")),
        (5, true, Some("CI_HEAD_CHANGED")),
    ] {
        let dir = lab(json!({"ci_timeout_seconds":10}))?;
        simulate(&dir, json!({"ci_delay":5}))?;
        let waiting = step(&dir, 0)?;
        assert_eq!(waiting["decision"], "WAIT", "{waiting}");
        assert_eq!(
            first(&waiting)["mockSends"],
            json!(["createRef", "createPR"])
        );
        assert_eq!(first(&waiting)["ci"]["next"], START + 5);
        simulate(&dir, json!({"ci_delay":5,"changed_sha":changed}))?;
        let done = step(&dir, after)?;
        if let Some(reason) = reason {
            assert_eq!(done["reason"], reason);
            assert_eq!(first(&done)["mockSends"], first(&waiting)["mockSends"]);
        } else {
            assert_eq!(done["decision"], "OBSERVED", "{done}");
            assert_eq!(
                first(&done)["mockSends"],
                json!(["createRef", "createPR", "publishStatus", "merge"])
            );
        }
    }
    Ok(())
}

#[test]
fn a41_a50_lost_reply_followed_by_revocation_allows_only_readback_and_observation() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let pending = step(&dir, 0)?;
    assert_eq!(pending["decision"], "RECONCILE", "{pending}");
    assert_eq!(first(&pending)["phase"], "UNKNOWN");
    Store::open(dir.path())?.stop(START, "REVOKED")?;
    let confirmed = step(&dir, 1)?;
    assert_eq!(confirmed["decision"], "SUSPENDED");
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED", "{confirmed}");
    assert_eq!(first(&confirmed)["mockSends"], first(&pending)["mockSends"]);
    assert_eq!(step(&dir, 2)?["count"], 1);
    Ok(())
}

#[test]
fn a50_unconfirmed_merge_cannot_be_resent_or_overtaken() -> Result<()> {
    let dir = lab(json!({"interval_seconds":1}))?;
    simulate(&dir, json!({"lose_reply":"merge"}))?;
    let state = step(&dir, 0)?;
    let git = Repository::open(dir.path(), false)?;
    let applied = git.tip()?;
    let path = dir
        .path()
        .join("jobs")
        .join(first(&state)["workId"].as_str().unwrap());
    let db = Connection::open(path.join("github.db"))?;
    let result: Vec<u8> = db.query_row("SELECT result FROM sends WHERE kind='merge'", [], |r| {
        r.get(0)
    })?;
    db.execute(
        "UPDATE sends SET result=? WHERE kind='merge'",
        [b"invalid data".to_vec()],
    )?;
    for time in [1, 2, 5, 30, 120, 121] {
        let pending = step(&dir, time)?;
        assert_eq!(pending["count"], 1);
        assert_eq!(first(&pending)["mockSends"], first(&state)["mockSends"]);
        assert_eq!(first(&pending)["phase"], "UNKNOWN");
        assert_eq!(git.tip()?, applied);
    }
    let last = status(dir.path())?;
    assert_eq!(
        first(&last)["operations"][3]["polls"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    db.execute("UPDATE sends SET result=? WHERE kind='merge'", [result])?;
    let confirmed = cycle(dir.path(), Clock::Fixed(START + 122), true)?;
    assert_eq!(first(&confirmed)["outcome"], "OBSERVED");
    assert_eq!(first(&confirmed)["mockSends"], first(&state)["mockSends"]);
    assert_eq!(
        first(&confirmed)["operations"][3]["polls"],
        first(&last)["operations"][3]["polls"]
    );
    Ok(())
}

#[test]
fn a51_observation_blocks_following_work_even_when_interval_is_long() -> Result<()> {
    let dir = lab(json!({"interval_seconds":30,"observation_seconds":10}))?;
    simulate(&dir, json!({"missing_observation":true}))?;
    let state = step(&dir, 0)?;
    assert_eq!(first(&state)["outcome"], "WAIT");
    assert_eq!(state["next"], START + 9);
    assert_eq!(step(&dir, 9)?["count"], 1);
    simulate(&dir, json!({}))?;
    let late = step(&dir, 10)?;
    assert_eq!(late["reason"], "OBSERVATION_OVERDUE");
    assert_eq!(first(&late)["outcome"], "OVERDUE");
    assert_eq!(step(&dir, 50)?["count"], 1);
    Ok(())
}

#[test]
fn a53_late_miss_and_failed_qualification_latch_across_healthy_restarts() -> Result<()> {
    let dir = lab(json!({}))?;
    let accepted = step(&dir, 0)?;
    simulate(&dir, json!({"late_miss":accepted["orders"][0]["key"]}))?;
    assert_eq!(step(&dir, 1)?["reason"], "CONFIRMED_MISS");
    simulate(&dir, json!({}))?;
    let suspended = step(&dir, 2)?;
    assert_eq!(suspended["orders"], accepted["orders"]);
    assert_eq!(suspended["reason"], "CONFIRMED_MISS");
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"failed_qualification":true}))?;
    assert_eq!(step(&dir, 0)?["reason"], "QUALIFICATION_FAILED");
    simulate(&dir, json!({}))?;
    assert_eq!(step(&dir, 1)?["count"], 0);
    Ok(())
}

#[test]
fn a46_recovery_confirms_an_old_send_but_requires_fresh_selection_for_the_next() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"lose_reply":"createRef"}))?;
    assert_eq!(step(&dir, 0)?["decision"], "RECONCILE");
    let path = dir.path().join("monitor.json");
    let mut source = read_json(&path)?;
    source["at"] = json!(START + 1);
    source["records"][0]["revision"] = json!(2);
    source["records"][0]["resolved"] = json!(true);
    source["expected"][0]["revision"] = json!(2);
    fs::write(path, serde_json::to_vec(&source)?)?;
    let recovered = step(&dir, 1)?;
    assert_eq!(first(&recovered)["operations"][0]["confirmed"], true);
    let stopped = step(&dir, 2)?;
    assert_eq!(stopped["reason"], "REAUTHORIZATION_FAILED");
    assert_eq!(first(&stopped)["mockSends"], json!(["createRef"]));
    Ok(())
}

#[test]
fn a47_crash_between_job_observation_and_scheduler_commit_is_recoverable() -> Result<()> {
    let dir = lab(json!({}))?;
    let db = Store::open(dir.path())?;
    let sealed = db.sealed()?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let (slot, deadline) = db.start(START, &grant.settings)?;
    let host = Host {
        dir: dir.path(),
        db,
        grant,
        authority: hash(&sealed),
        clock: Clock::Fixed(START),
        deadline,
        slot,
    };
    let original = host.process()?;
    assert_eq!(original["decision"], "OBSERVED");
    let snapshot = original["settlement"]["job"].clone();
    host.db.0.execute_batch("CREATE TRIGGER reject_finish BEFORE UPDATE OF finished ON slots BEGIN SELECT RAISE(ABORT,'HALT'); END;")?;
    assert!(host.db.finish(slot, START, START + 1, &original).is_err());
    assert!(host.db.active()?.is_some());
    host.db.0.execute_batch("DROP TRIGGER reject_finish")?;
    drop(host);
    let resumed = step(&dir, 1)?;
    assert_eq!(resumed["count"], 1);
    assert_eq!(first(&resumed), &snapshot);
    assert_eq!(resumed["reserved"], 15);
    assert_eq!(resumed["spent"], 5);
    Ok(())
}

#[test]
fn a52_only_another_method_for_the_same_goal_inherits_an_unmet_observation() -> Result<()> {
    let dir = lab(json!({}))?;
    simulate(&dir, json!({"unmet":"list"}))?;
    let first_round = step(&dir, 0)?;
    assert_eq!(first(&first_round)["outcome"], "REEVALUATE");
    let second = step(&dir, 1)?;
    assert_eq!(first(&second), first(&first_round));
    let evidence = Store::open(dir.path())?.scan(Some(2))?;
    assert_eq!(
        evidence["referrals"]["search"]["from"],
        first_round["orders"][0]["key"]
    );
    assert_eq!(
        evidence["referrals"]["search"]["merge"],
        first(&first_round)["merge"]["head"]
    );
    assert_eq!(second["count"], 2);
    assert_eq!(step(&dir, 2)?["decision"], "IDLE");
    Ok(())
}

#[test]
fn a54_missing_evidence_prevents_next_order_even_after_prior_success() -> Result<()> {
    let dir = lab(json!({}))?;
    let one = step(&dir, 0)?;
    let job_dir = dir
        .path()
        .join("jobs")
        .join(first(&one)["workId"].as_str().unwrap());
    Connection::open(job_dir.join("evidence.db"))?.execute("DELETE FROM evidence", [])?;
    let held = step(&dir, 1)?;
    assert_eq!(held["decision"], "SUSPENDED");
    assert_eq!(held["count"], 1);
    assert_eq!(held["orders"], one["orders"]);
    Ok(())
}

#[test]
fn a53_watchdog_remembers_a_transient_qualification_failure() -> Result<()> {
    let dir = tempdir()?;
    init(dir.path(), None)?;
    simulate(&dir, json!({"failed_qualification":true}))?;
    assert_eq!(monitor(dir.path())?["reason"], "QUALIFICATION_FAILED");
    simulate(&dir, json!({}))?;
    assert_eq!(
        tick(dir.path(), Clock::System)?["reason"],
        "QUALIFICATION_FAILED"
    );
    Ok(())
}

#[test]
fn inventory_and_search_share_the_same_history_and_keep_their_own_criteria() -> Result<()> {
    let mut cfg = contract::parse(include_bytes!("../../../spec/autonomy.example.json"))?;
    cfg["repo"] = json!(305);
    cfg["profiles"][0] = json!({"rule":{"id":"stock","goal":"inventory","priority":1,
        "min_samples":100,"limit":0,"audience":"倉庫担当者","hypothesis":"残数5以下で在庫警告を表示","refute":"残数5で警告なし、または6で警告"},
        "api":{"file":"src/stock.ts","method":"lowStock","behavior":"threshold-5"},"initial":{"samples":250,"failures":6}});
    cfg["profiles"][1]["rule"]["priority"] = json!(2);
    let dir = lab(cfg)?;
    simulate(&dir, json!({"bad_first":"stock"}))?;
    let inventory = step(&dir, 0)?;
    assert_eq!(inventory["reserved"], 15);
    assert_eq!(inventory["spent"], 10, "{inventory}");
    assert_eq!(first(&inventory)["trials"][0]["failures"], 1);
    assert_eq!(first(&inventory)["trials"][1]["failures"], 0);
    assert_eq!(first(&inventory)["mockSends"].as_array().unwrap().len(), 4);
    assert_eq!(inventory["orders"][0]["id"], "stock", "{inventory}");
    let probe = &first(&inventory)["probes"][0]["data"]["values"];
    assert_eq!(probe["atThreshold"], true);
    assert_eq!(probe["aboveThreshold"], false);
    let later = step(&dir, 1)?;
    assert_eq!(
        later["orders"][1]["job"]["base"],
        first(&inventory)["merge"]["head"]
    );
    assert_eq!(later["orders"][1]["job"]["outcome"], "OBSERVED");
    let product = Repository::open(dir.path(), false)?;
    assert_eq!(
        product.source_at(&product.tip()?, "src/stock.ts")?,
        product.source_at(
            first(&inventory)["merge"]["head"].as_str().unwrap(),
            "src/stock.ts"
        )?
    );
    Ok(())
}
