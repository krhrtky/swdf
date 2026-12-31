use super::{digest, number, positive, text};
use crate::{call, ledger::Ledger};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::HashSet};
pub(super) fn rank(c: &Value) -> (u64, Reverse<u64>, u64, &str) {
    (
        number(&c["priority"]),
        Reverse(number(&c["impact"])),
        number(&c["firstSeen"]),
        c["id"].as_str().unwrap_or_default(),
    )
}

pub(super) fn ranked(candidates: &[Value]) -> Result<Vec<&Value>> {
    let mut ids = HashSet::new();
    let mut proposed = Vec::new();
    for candidate in candidates.iter().filter(|c| c["reason"] == "PROPOSE") {
        let id = super::string(&candidate["id"])?;
        ensure!(ids.insert(id), "DUPLICATE");
        ensure!(
            ["priority", "impact", "firstSeen"]
                .iter()
                .all(|&field| candidate[field].is_u64()),
            "RANK"
        );
        proposed.push(candidate);
    }
    proposed.sort_by_key(|&candidate| rank(candidate));
    Ok(proposed)
}

pub(super) fn dispatch<T>(
    selection: &Value,
    save: impl FnOnce() -> Result<T>,
    execute: impl FnOnce(&Value, &str, T) -> Result<Value>,
) -> Result<Value> {
    crate::github::oid(&selection["base"])?;
    let ranked = ranked(selection["candidates"].as_array().context("CANDIDATES")?)?;
    let selected = ranked.first();
    ensure!(
        selection.get("selected") == Some(selected.map_or(&Value::Null, |c| &c["id"])),
        "SELECTION"
    );
    let reference = digest(selection);
    let intake = save()?;
    let mut result = match selected {
        Some(candidate) => execute(candidate, &reference, intake)?,
        None => json!({"result":"IDLE"}),
    };
    result["selectionRef"] = reference.into();
    Ok(result)
}

pub(super) fn check_merge(w: &Value, job: &Value) -> Result<()> {
    ensure!(
        job["phase"] == "MERGED"
            && job["id"] == w["key"]
            && job["pending"].is_null()
            && text(&job["merge"])
            && job["merge"] == w["tracking"]["merge"]
            && text(&job["candidate"]["tree"])
            && job["candidate"]["tree"] == w["tree"],
        "MERGE"
    );
    Ok(())
}

pub(super) fn classify(w: &Value, r: &Value) -> Result<Option<Value>> {
    if r["key"] != w["key"] || r["merge"] != w["tracking"]["merge"] {
        return Ok(None);
    }
    let mut row = r.clone();
    if r["missed"] == true || r["guardViolation"] == true || r["unauthorized"] == true {
        row["missed"] = true.into();
        return Ok(Some(row));
    }
    let obs = &w["observation"];
    let goal = &w["goal"];
    if r["tree"] != w["tree"]
        || r["plan"] != digest(w)
        || r["metric"] != goal["metric"]
        || r["unit"] != goal["unit"]
        || r["denominator"] != goal["denominator"]
        || r["period"] != goal["period"]
        || r["missed"] != false
        || r["guardViolation"] != false
        || r["unauthorized"] != false
        || !text(&r["evidence"])
        || !positive(&r["at"])
        || !positive(&r["samples"])
        || number(&r["samples"]) < number(&obs["minimum"])
        || r["failures"]
            .as_u64()
            .is_none_or(|n| n > number(&r["samples"]))
        || (obs["kind"] == "usage" && (r["deployed"] != r["merge"] || !text(&r["usageEvidence"])))
    {
        return Ok(None);
    }
    row["met"] = (r["failures"] == 0).into();
    Ok(Some(row))
}

pub(super) fn outcome(w: &Value, row: &Value, conflict: bool, now: u64) -> &'static str {
    if row["missed"] == true || conflict || !text(&row["id"]) {
        "SUSPENDED"
    } else if now >= number(&w["tracking"]["deadline"])
        || number(&row["at"]) > now
        || number(&row["at"]) < number(&w["tracking"]["confirmedAt"])
    {
        "UNVERIFIED"
    } else if row["met"] == true {
        "OBSERVED"
    } else {
        "REEVALUATE"
    }
}

pub(crate) trait Job {
    fn ledger(&self) -> &Ledger;
    fn build(&mut self, job: &Value) -> Result<Value>;
    fn verify(&mut self, job: &Value) -> Result<Value>;
    fn publish(&mut self, job: &Value) -> Result<Value>;
    fn observe(&mut self, job: &Value) -> Result<Value>;
}

pub(crate) fn drive(job: &mut impl Job, start: &Value) -> Result<Value> {
    let mut state = start.clone();
    while job.ledger().current(&state)? {
        let step = call("workflow.step", std::slice::from_ref(&state))?;
        let next = match step.as_str() {
            Some("OBSERVE") => job.observe(&state)?,
            Some("BUILD") => job.build(&state)?,
            Some("VERIFY") => job.verify(&state)?,
            Some("PUBLISH") => job.publish(&state)?,
            Some("WAIT" | "STOP") => return Ok(state),
            _ => bail!("STATE"),
        };
        if next.is_null() {
            break;
        }
        state = next;
    }
    job.ledger().load(start["id"].as_str().context("STATE")?)
}

#[test]
fn ranking_excludes_deferred_work_and_rejects_ambiguous_proposals() -> Result<()> {
    use serde_json::json;

    let first = json!({"id":"a","reason":"PROPOSE","priority":0,"impact":1,"firstSeen":0});
    let second = json!({"id":"b","reason":"PROPOSE","priority":0,"impact":0,"firstSeen":0});
    let rows = [second.clone(), json!({"reason":"DEFER"}), first.clone()];
    assert_eq!(ranked(&rows)?, [&first, &second]);
    assert!(ranked(&[first.clone(), first.clone()]).is_err());
    for (field, invalid) in [
        ("id", json!(" ")),
        ("priority", json!(-1)),
        ("impact", json!(1.5)),
        ("firstSeen", Value::Null),
    ] {
        let mut row = first.clone();
        row[field] = invalid;
        assert!(ranked(&[row]).is_err(), "{field}");
    }
    Ok(())
}

#[test]
fn only_the_recorded_winner_can_start_and_idle_has_no_side_effects_on_jobs() -> Result<()> {
    use std::cell::Cell;
    let mut selection = json!({"base":"a".repeat(40),"selected":"low","candidates":[
        {"id":"low","impact":1,"priority":2,"firstSeen":0,"reason":"PROPOSE"},
        {"id":"high","impact":2,"priority":2,"firstSeen":0,"reason":"PROPOSE"}
    ]});
    let saved = Cell::new(false);
    let save = || {
        saved.set(true);
        Ok(())
    };
    let run = |c: &Value, _: &str, (): ()| {
        assert!(saved.get());
        Ok(json!({"id":c["id"]}))
    };
    assert!(dispatch(&selection, save, run).is_err());
    assert!(!saved.get());
    selection["selected"] = "high".into();
    assert!(dispatch(&selection, || bail!("INTAKE"), run).is_err());
    let result = dispatch(&selection, save, run)?;
    assert_eq!(result["id"], "high");
    assert_eq!(result["selectionRef"], digest(&selection));
    selection["selected"] = Value::Null;
    selection["candidates"] = json!([]);
    assert_eq!(
        dispatch(&selection, save, |_, _, _| unreachable!())?["result"],
        "IDLE"
    );
    Ok(())
}
