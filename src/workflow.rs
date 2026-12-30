use crate::digest;
use Phase::*;
use serde::Deserialize;
use serde_json::{Value, json};

const WRITES: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];
const POLL_OFFSETS: [u64; 4] = [0, 5, 30, 120];

#[derive(PartialEq, Eq, Clone, Copy, Deserialize, Debug)]
#[serde(rename_all = "UPPERCASE")]
enum Phase {
    Admitted,
    Build,
    Verify,
    Publishing,
    Published,
    Issued,
    Unknown,
    Merged,
    Incident,
    Held,
}

impl Phase {
    fn of(job: &Value) -> Result<Self, String> {
        serde_json::from_value(job["phase"].clone()).map_err(|_| "STATE".into())
    }

    fn terminal(self) -> bool {
        matches!(self, Merged | Incident | Held)
    }

    fn allows(self, next: Self) -> bool {
        !self.terminal()
            && (self == next
                || matches!(
                    (self, next),
                    (_, Incident | Held)
                        | (Admitted, Build)
                        | (Build, Verify)
                        | (Verify, Build | Publishing)
                        | (Publishing, Published | Unknown)
                        | (Published, Issued)
                        | (Issued, Unknown | Merged)
                        | (Unknown, Publishing | Merged)
                ))
    }
}

fn step(job: &Value) -> Result<Value, String> {
    let phase = Phase::of(job)?;
    let action = if phase.terminal() {
        "STOP"
    } else if !job["pending"].is_null() {
        "OBSERVE"
    } else {
        match phase {
            Admitted => "BUILD",
            Build => "WAIT",
            Verify => "VERIFY",
            Publishing | Published => "PUBLISH",
            _ => return Err("STATE".into()),
        }
    };
    Ok(json!(action))
}

fn transition(old: &Value, job: &Value, evidence: &Value) -> Result<Value, String> {
    let next = Phase::of(job)?;
    if old.is_null() {
        if !matches!(next, Admitted | Held) {
            return Err("INITIAL_PHASE".into());
        }
    } else {
        if !Phase::of(old)?.allows(next) {
            return Err("TRANSITION".into());
        }
        if !old["pending"].is_null() && next == Held && evidence["state"] != "REJECTED" {
            return Err("UNRESOLVED".into());
        }
        if old["id"] != job["id"] || old["order"] != job["order"] {
            return Err("STATE".into());
        }
    }
    let order = &job["order"];
    let id = format!(
        "{}/{}",
        order["repo"],
        order["workId"].as_str().ok_or("STATE")?
    );
    if job["id"] != id || (next.terminal() && !job["pending"].is_null()) {
        return Err("STATE".into());
    }
    let wait = &job["ciWait"];
    if !wait.is_null() {
        let deadline = wait["deadline"].as_u64().ok_or("STATE")?;
        if job["approvalSource"] != "delegation"
            || !job["pending"].is_null()
            || !matches!(
                (next, wait["kind"].as_str()),
                (Publishing, Some("publishStatus")) | (Published, Some("merge"))
            )
            || !matches!(wait["reason"].as_str(), Some("TEST_MERGE" | "CHECKS"))
            || wait["nextPoll"].as_u64().ok_or("STATE")? > deadline
            || deadline > job["deadline"].as_u64().ok_or("STATE")?
            || old["ciWait"]["deadline"]
                .as_u64()
                .is_some_and(|d| deadline > d)
        {
            return Err("STATE".into());
        }
    }
    Ok(if next.terminal() {
        Value::Null
    } else {
        json!(format!(
            "{}/{}",
            order["repo"],
            order["target"].as_str().ok_or("STATE")?
        ))
    })
}

fn reserve(
    job: &Value,
    runtime: &Value,
    failures: &Value,
    interrupted: bool,
) -> Result<Value, String> {
    let mut prior = job["priorFailures"].as_array().ok_or("STATE")?.clone();
    let mut failed = failures.as_array().ok_or("STATE")?.clone();
    if !interrupted && !failed.is_empty() {
        failed.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        let signature = json!(digest(&json!([job["candidate"]["tree"], failed])));
        if prior.contains(&signature) {
            return Err("REPEATED".into());
        }
        prior.push(signature);
    }
    let cap = runtime["cap"].as_u64().ok_or("BUDGET")?;
    let budget = runtime["budget"].as_u64().ok_or("BUDGET")?;
    let used = job["attempt"].as_u64().ok_or("BUDGET")?;
    let cost = job["cost"].as_u64().ok_or("BUDGET")?;
    if used >= 3
        || cap == 0
        || cap.checked_mul(used) != Some(cost)
        || cap > budget.saturating_sub(cost)
    {
        return Err("BUDGET".into());
    }
    let attempt = used + 1;
    let key = digest(&json!([
        job["id"],
        job["orderDigest"],
        attempt,
        runtime["model"],
        cap
    ]));
    Ok(
        json!({"phase":"BUILD","attempt":attempt,"reservation":key,"failures":failures,
        "priorFailures":prior,"cost":cost+cap,"remaining":budget-cost-cap}),
    )
}

fn check_write(
    job: &Value,
    kind: &Value,
    request: &Value,
    remote: &Value,
    spent: bool,
) -> Result<Value, String> {
    let (order, candidate) = (&job["order"], &job["candidate"]);
    if request["kind"] != *kind
        || request["head"] != candidate["head"]
        || ["repo", "target", "base"]
            .iter()
            .any(|k| remote[*k] != order[*k])
        || remote["head"] != candidate["head"]
        || remote["tree"] != candidate["tree"]
        || remote["pr"] != job["pr"]
        || remote["strict"] != true
        || remote["protected"] != true
    {
        return Err("REF".into());
    }
    let done = job["done"].as_array().ok_or("STATE")?;
    if spent
        || !job["pending"].is_null()
        || WRITES.get(done.len()).copied() != kind.as_str()
        || done.iter().zip(WRITES).any(|(a, b)| a != b)
    {
        return Err("SPENT".into());
    }
    Ok(Value::Bool(true))
}

fn unresolved(
    job: &Value,
    now: &Value,
    retry_after: &Value,
    manual: bool,
) -> Result<Value, String> {
    let polls = job["polls"]
        .as_u64()
        .ok_or("STATE")?
        .saturating_add(u64::from(!manual));
    let next = now.as_u64().filter(|t| *t > 0).and_then(|at| {
        let offset = POLL_OFFSETS.get(polls as usize)?;
        let earliest = job["issuedAt"].as_u64()?.checked_add(*offset)?;
        Some(earliest.max(at.checked_add(retry_after.as_u64().unwrap_or_default())?))
    });
    Ok(json!({"phase":"UNKNOWN","polls":polls,"lastQuery":now,"nextPoll":next}))
}

pub fn decide(op: &str, args: &[Value]) -> Result<Value, String> {
    match (op, args) {
        ("workflow.step", [job]) => step(job),
        ("workflow.transition", [old, job, evidence]) => transition(old, job, evidence),
        ("workflow.reserve", [job, runtime, failures, interrupted]) => reserve(
            job,
            runtime,
            failures,
            interrupted.as_bool().ok_or("STATE")?,
        ),
        ("workflow.issue", [job, kind, request, remote, spent]) => {
            check_write(job, kind, request, remote, spent.as_bool().ok_or("STATE")?)
        }
        ("workflow.unknown", [job, now, retry, manual]) => {
            unresolved(job, now, retry, manual.as_bool().ok_or("STATE")?)
        }
        ("workflow.writes", []) => Ok(json!(WRITES)),
        ("workflow.polls", []) => Ok(json!(POLL_OFFSETS.len())),
        _ => Err("STATE".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_response_cannot_authorize_a_second_issue() {
        assert!(!Unknown.allows(Issued));
        assert!(Unknown.allows(Merged));
        for phase in [Held, Incident, Merged] {
            assert!(!phase.allows(Admitted));
            assert!(!phase.allows(phase));
        }
    }

    #[test]
    fn interrupted_reservation_is_never_refunded() {
        let runtime = json!({"cap":10,"budget":19,"model":"example"});
        let job = json!({"cost":10,"attempt":1,"priorFailures":[]});
        assert_eq!(
            reserve(&job, &runtime, &json!([]), true).unwrap_err(),
            "BUDGET"
        );
    }
}
