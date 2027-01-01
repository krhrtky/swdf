mod wire;

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde_json::{Value, json};

pub use wire::{canonical, hash, parse, valid_answer, valid_order};

pub fn policy_digest(plan: &Value) -> String {
    hash(&json!([
        plan["orderDigest"],
        plan["profileDigest"],
        plan["allow"],
        plan["app"],
        plan["tests"],
        plan["mutations"],
        plan["inputs"],
        plan["epoch"],
        plan["qualification"]
    ]))
}

fn sorted_by_id(rows: &Value) -> Vec<Value> {
    let mut records = rows.as_array().cloned().unwrap_or_default();
    records.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    records
}

pub fn receipt_digest(proof: &Value) -> String {
    let mut reports = sorted_by_id(&proof["reports"]);
    for report in &mut reports {
        if let Some(ids) = report["ran"].as_array_mut() {
            ids.sort_unstable_by(|a, b| a.as_str().cmp(&b.as_str()));
        }
    }
    hash(&json!([
        proof["binding"],
        reports,
        proof["positiveControl"],
        sorted_by_id(&proof["mutations"])
    ]))
}

pub fn lookup(args: &[Value]) -> Value {
    let [order, records] = args else {
        return json!("INVALID_ORDER");
    };
    if !valid_order(order) {
        return json!("INVALID_ORDER");
    }
    let Some(records) = records.as_array() else {
        return json!("UNKNOWN");
    };
    if !records.iter().all(wire::valid_ledger_key) {
        return json!("UNKNOWN");
    }
    let mut matching = records
        .iter()
        .filter(|row| row["repo"] == order["repo"] && row["workId"] == order["workId"]);
    let Some(row) = matching.next() else {
        if !criteria_issues(order).is_empty() {
            return json!("HELD");
        }
        return json!("NEW");
    };
    if matching.next().is_some() || !wire::valid_ledger_digest(&row["orderDigest"]) {
        return json!("UNKNOWN");
    }
    if row["orderDigest"] != hash(order) {
        return json!("KEY_CONFLICT");
    }
    let result = &row["result"];
    let present = |field: &Value| field.as_str().is_some_and(|s| !s.trim().is_empty());
    let reference = &result["auditRef"];
    if !present(&result["phase"])
        || !(present(reference) || (reference.is_u64() && wire::safe_numbers(reference)))
    {
        return json!("UNKNOWN");
    }
    result.clone()
}

pub(crate) enum CriterionIssue<'a> {
    Duplicate(&'a str),
    Contradiction(&'a str),
}

pub(crate) fn criteria_issues(order: &Value) -> Vec<CriterionIssue<'_>> {
    let mut ids = BTreeSet::new();
    let mut outcomes = BTreeMap::new();
    let mut issues = Vec::new();
    for ac in order["criteria"].as_array().unwrap() {
        let id = ac["id"].as_str().unwrap();
        if !ids.insert(id) {
            issues.push(CriterionIssue::Duplicate(id));
        }
        let input = (ac["given"].as_str().unwrap(), ac["when"].as_str().unwrap());
        let expected = ac["then"].as_str().unwrap();
        if *outcomes.entry(input).or_insert(expected) != expected {
            issues.push(CriterionIssue::Contradiction(id));
        }
    }
    issues
}

fn ids(list: &Value) -> BTreeSet<&str> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect()
}

fn allowed_files(order: &Value, plan: &Value) -> bool {
    let paths = ids(&order["files"]);
    let normalized: BTreeSet<_> = paths.iter().map(|p| p.to_ascii_lowercase()).collect();
    paths.len() == normalized.len() && paths.is_subset(&ids(&plan["allow"]))
}

fn valid_schedule(q: &Value) -> bool {
    let issued = q["issuedAt"].as_u64().unwrap();
    let expires = q["expiresAt"].as_u64().unwrap();
    let mut slots = BTreeSet::new();
    q["schedule"].as_array().unwrap().iter().all(|slot| {
        let start = slot["start"].as_u64().unwrap();
        let deadline = slot["deadline"].as_u64().unwrap();
        slots.insert(slot["id"].as_str().unwrap())
            && issued <= start
            && start < deadline
            && deadline <= expires
    })
}

fn valid_plan(order: &Value, plan: &Value) -> bool {
    if !criteria_issues(order).is_empty() || !valid_schedule(&plan["qualification"]) {
        return false;
    }
    let criteria = order["criteria"].as_array().unwrap();
    let tests = plan["tests"].as_object().unwrap();
    let mutations = plan["mutations"].as_object().unwrap();
    let mut uncovered: BTreeSet<_> = criteria
        .iter()
        .map(|ac| ac["id"].as_str().unwrap())
        .collect();
    let suites = ["static", "regression", "runtime", "control"]
        .map(String::from)
        .into_iter()
        .chain(
            uncovered
                .iter()
                .flat_map(|id| [format!("public-{id}"), format!("private-{id}")]),
        )
        .collect::<BTreeSet<_>>();
    if suites != tests.keys().cloned().collect() {
        return false;
    }
    let mut controls = BTreeSet::from(["red-before", "good-reference"]);
    for (id, witness) in mutations {
        let suite = witness["suite"].as_str().unwrap();
        let Some(cases) = tests.get(suite) else {
            return false;
        };
        if !controls.insert(id) || !cases.as_array().unwrap().contains(&witness["caseId"]) {
            return false;
        }
        let (_, ac) = suite.split_once('-').unwrap();
        uncovered.remove(ac);
    }
    uncovered.is_empty() && controls == ids(&tests["control"])
}

pub fn verify_approval(envelope: &Value, key: &[u8]) -> Result<()> {
    ensure!(
        wire::APPROVAL.is_valid(envelope) && wire::safe_numbers(envelope),
        "FORMAT"
    );
    let data = &envelope["data"];
    let signature = STANDARD.decode(envelope["signature"].as_str().unwrap())?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(&canonical(data), &signature)
        .map_err(|_| anyhow!("SIGNATURE"))?;
    let order = &data["order"];
    let plan = &data["plan"];
    ensure!(
        valid_order(order) && plan["orderDigest"] == hash(order),
        "ORDER"
    );
    ensure!(valid_plan(order, plan), "PLAN");
    ensure!(allowed_files(order, plan), "SCOPE");
    ensure!(plan["policyDigest"] == policy_digest(plan), "POLICY");
    for (name, manifest) in data["lists"].as_object().unwrap() {
        ensure!(plan["inputs"][name] == hash(manifest), "STALE");
    }
    if let Some(previous) = data["previous"].as_str() {
        let (repo, work_id) = previous.split_once('/').unwrap();
        ensure!(
            repo.parse::<u64>().ok() == order["repo"].as_u64() && work_id != order["workId"],
            "PREVIOUS"
        );
    }
    Ok(())
}

pub fn require_current(data: &Value, now: u64, generation: u64, revoked: bool) -> Result<()> {
    let q = &data["plan"]["qualification"];
    ensure!(!revoked, "REVOKED");
    ensure!(
        q["generation"].as_u64() == Some(generation) && generation > 0,
        "QUALIFICATION"
    );
    ensure!(
        q["issuedAt"].as_u64().is_some_and(|start| start <= now)
            && q["expiresAt"].as_u64().is_some_and(|end| now < end)
            && data["expiresAt"].as_u64().is_some_and(|end| now < end),
        "EXPIRED"
    );
    Ok(())
}

fn valid_runs(qualification: &Value, health: &Value, now: u64) -> bool {
    let mut completed = BTreeMap::new();
    for run in health["runs"].as_array().unwrap() {
        let id = run["id"].as_str().unwrap();
        let at = run["completedAt"].as_u64().unwrap();
        if run["configDigest"] != qualification["configDigest"]
            || run["generation"] != qualification["generation"]
            || run["trigger"] != "SCHEDULED"
            || run["authenticated"] != true
            || run["verdict"] != "PASS"
            || at > now
            || completed.insert(id, at).is_some()
        {
            return false;
        }
    }
    qualification["schedule"]
        .as_array()
        .unwrap()
        .iter()
        .all(|slot| {
            let deadline = slot["deadline"].as_u64().unwrap();
            match completed.remove(slot["id"].as_str().unwrap()) {
                Some(at) => slot["start"].as_u64().unwrap() <= at && at < deadline,
                None => now < deadline,
            }
        })
        && completed.is_empty()
}

pub fn healthy(order: &Value, qualification: &Value, health: &Value) -> bool {
    if !wire::valid_health(qualification, health) || !valid_schedule(qualification) {
        return false;
    }
    let h = health;
    let q = qualification;
    let now = h["now"].as_u64().unwrap();
    let monitor = h["monitorAt"].as_u64().unwrap();
    let issued = q["issuedAt"].as_u64().unwrap();
    h["state"] == "HEALTHY"
        && h["trustedClock"] == true
        && h["evidenceAuthenticated"] == true
        && h["repo"] == order["repo"]
        && h["target"] == order["target"]
        && h["changeClass"] == q["changeClass"]
        && h["configDigest"] == q["configDigest"]
        && h["generation"] == q["generation"]
        && issued <= now
        && now < q["expiresAt"].as_u64().unwrap()
        && issued <= monitor
        && monitor <= now
        && now - monitor < q["maxGap"].as_u64().unwrap()
        && valid_runs(q, h, now)
}

fn capable(plan: &Value, proof: &Value) -> bool {
    let expected = plan["mutations"].as_object().unwrap();
    let actual = proof["mutations"].as_array().unwrap();
    let mut seen = BTreeSet::new();
    proof["positiveControl"] == "PASS"
        && actual.len() == expected.len()
        && actual.iter().all(|m| {
            let id = m["id"].as_str().unwrap();
            seen.insert(id)
                && m["outcome"] == "KILLED"
                && expected.get(id) == Some(&m["detectedBy"])
        })
}

pub fn gate(snapshot: &Value) -> &'static str {
    if !wire::SNAPSHOT.is_valid(snapshot) || !wire::safe_numbers(snapshot) {
        return "FORMAT";
    }
    let order = &snapshot["order"];
    let plan = &snapshot["plan"];
    let candidate = &snapshot["candidate"];
    let proof = &snapshot["proof"];
    let live = &snapshot["live"];
    if order["target"] == "HEAD" || plan["orderDigest"] != hash(order) {
        return "ORDER";
    }
    if !valid_plan(order, plan) {
        return "PLAN";
    }
    if !allowed_files(order, plan) || ids(&candidate["modified"]) != ids(&order["files"]) {
        return "SCOPE";
    }
    if plan["policyDigest"] != policy_digest(plan) {
        return "POLICY";
    }
    if candidate["parents"] != json!([order["base"]]) {
        return "PARENT";
    }
    let binding = hash(&json!([
        plan["orderDigest"],
        plan["policyDigest"],
        candidate["attempt"],
        candidate["head"],
        candidate["tree"]
    ]));
    if proof["verified"] != true || proof["binding"] != binding {
        return "BINDING";
    }
    let reports = proof["reports"].as_array().unwrap();
    let tests = plan["tests"].as_object().unwrap();
    let names: BTreeSet<_> = reports.iter().map(|r| r["id"].as_str().unwrap()).collect();
    if names.len() != reports.len() || names != tests.keys().map(String::as_str).collect() {
        return "REPORTS";
    }
    if reports
        .iter()
        .any(|r| r["result"] != "PASS" || ids(&r["ran"]) != ids(&tests[r["id"].as_str().unwrap()]))
    {
        return "RESULT";
    }
    if !capable(plan, proof) {
        return "CAPABILITY";
    }
    if live["receiptDigest"] != receipt_digest(proof) {
        return "RECEIPT";
    }
    if live["inputs"] != plan["inputs"] || live["epoch"] != plan["epoch"] {
        return "STALE";
    }
    if ["repo", "target", "base"]
        .iter()
        .any(|k| live[k] != order[k])
        || ["head", "tree", "pr"]
            .iter()
            .any(|k| live[k] != candidate[k])
    {
        return "REF";
    }
    if !healthy(order, &plan["qualification"], &live["health"]) {
        return "QUALIFICATION";
    }
    if live["policyDigest"] != plan["policyDigest"]
        || live["app"] != plan["app"]
        || live["status"] != "success"
        || [
            "strict",
            "protected",
            "eligible",
            "authorized",
            "withinBudget",
            "unspent",
        ]
        .iter()
        .any(|k| live[k] != true)
    {
        return "GUARD";
    }
    "ALLOW_INTENT"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signed() -> (Value, Vec<u8>) {
        let vector = parse(include_bytes!(
            "../verification/fixtures/approval-vector.json"
        ))
        .unwrap();
        let key = STANDARD
            .decode(vector["testPublicKey"].as_str().unwrap())
            .unwrap();
        (vector["envelope"].clone(), key)
    }

    fn reversed_keys(v: &Value) -> String {
        match v {
            Value::Object(fields) => {
                let fields = fields
                    .iter()
                    .rev()
                    .map(|(name, item)| format!("{}:{}", json!(name), reversed_keys(item)))
                    .collect::<Vec<_>>();
                format!("{{{}}}", fields.join(","))
            }
            Value::Array(items) => {
                let values = items.iter().map(reversed_keys).collect::<Vec<_>>();
                format!("[{}]", values.join(","))
            }
            _ => v.to_string(),
        }
    }

    #[test]
    fn s01_s02_signature_is_over_exact_data_bytes_and_independent_of_object_order() {
        let (envelope, key) = signed();
        let data = &envelope["data"];
        assert_eq!(canonical(data).len(), 3060);
        assert_eq!(
            hash(data),
            "dd2925c56ab0fbf4c23576750fc7776bb49e335938a5b9fd503ee2922d5c266c"
        );
        verify_approval(&envelope, &key).unwrap();
        let reversed = parse(reversed_keys(&envelope).as_bytes()).unwrap();
        assert_eq!(hash(&reversed["data"]), hash(data));
        verify_approval(&reversed, &key).unwrap();
        assert!(canonical(&data["lists"]["tests"]).starts_with(br#"{"2":"#));
        assert!(verify_approval(&envelope, &[0; 32]).is_err());
    }

    #[test]
    fn s03_every_approved_field_is_bound_to_the_signature() {
        let (envelope, key) = signed();
        for edit in ["start", "expiry", "criteria", "mode"] {
            let mut altered = envelope.clone();
            let data = &mut altered["data"];
            match edit {
                "start" => {
                    data.as_object_mut().unwrap().remove("start");
                }
                "expiry" => data["expiresAt"] = json!(1800001201),
                "criteria" => data["order"]["criteria"].as_array_mut().unwrap().reverse(),
                "mode" => data["mode"] = json!("auto"),
                _ => unreachable!(),
            }
            assert_eq!(
                verify_approval(&altered, &key).unwrap_err().to_string(),
                "SIGNATURE"
            );
        }
    }

    #[test]
    fn s04_wrong_input_role_and_extra_fields_are_rejected_before_signature_verification() {
        let (envelope, key) = signed();
        for (path, value) in [
            ("/data/start", Value::Null),
            ("/signature", json!("AA==")),
            ("/data/lists/tests", json!({})),
            ("/data/type", json!("delegatedApproval")),
            ("/data", {
                let mut data = envelope["data"].clone();
                data["live"] = json!({});
                data
            }),
        ] {
            let mut altered = envelope.clone();
            *altered.pointer_mut(path).unwrap() = value;
            assert_eq!(
                verify_approval(&altered, &key).unwrap_err().to_string(),
                "FORMAT"
            );
        }
    }

    #[test]
    fn s05_good_signature_does_not_override_expiry_revocation_or_generation() {
        let (envelope, key) = signed();
        verify_approval(&envelope, &key).unwrap();
        let data = &envelope["data"];
        require_current(data, 1800001199, 3, false).unwrap();
        assert!(require_current(data, 1800001200, 3, false).is_err());
        assert!(require_current(data, 1800001199, 4, false).is_err());
        assert!(require_current(data, 1800001199, 3, true).is_err());
        assert!(require_current(data, 1799999999, 3, false).is_err());
    }

    #[test]
    fn a_new_order_with_conflicting_expectations_cannot_be_approved_or_published() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let mut snapshot = parse(include_bytes!("../verification/fixtures/example.json")).unwrap();
        let mut envelope = signed().0;
        for request in [&mut snapshot, &mut envelope["data"]] {
            let criteria = &mut request["order"]["criteria"];
            criteria[1]["given"] = criteria[0]["given"].clone();
            request["plan"]["orderDigest"] = json!(hash(&request["order"]));
            request["plan"]["policyDigest"] = json!(policy_digest(&request["plan"]));
        }
        let key = Ed25519KeyPair::from_seed_unchecked(&[1; 32]).unwrap();
        envelope["signature"] = json!(STANDARD.encode(key.sign(&canonical(&envelope["data"]))));
        let c = &snapshot["candidate"];
        snapshot["proof"]["binding"] = json!(hash(&json!([
            snapshot["plan"]["orderDigest"],
            snapshot["plan"]["policyDigest"],
            c["attempt"],
            c["head"],
            c["tree"]
        ])));
        snapshot["live"]["policyDigest"] = snapshot["plan"]["policyDigest"].clone();
        snapshot["live"]["receiptDigest"] = json!(receipt_digest(&snapshot["proof"]));
        assert_eq!(gate(&snapshot), "PLAN");
        assert_eq!(
            verify_approval(&envelope, key.public_key().as_ref())
                .unwrap_err()
                .to_string(),
            "PLAN"
        );
        assert_eq!(lookup(&[snapshot["order"].clone(), json!([])]), "HELD");
    }

    #[test]
    fn missing_ledger_identity_or_audit_evidence_is_not_a_new_or_completed_order() {
        let order =
            parse(include_bytes!("../verification/fixtures/example.json")).unwrap()["order"].take();
        let record = json!({"repo":order["repo"], "workId":order["workId"],
            "orderDigest":hash(&order),"result":{"phase":"MERGED","auditRef":"audit-17"}});
        let mut local = record.clone();
        local["result"]["auditRef"] = json!(17);
        assert_eq!(lookup(&[order.clone(), json!([local])]), local["result"]);
        for field in [
            "/repo",
            "/workId",
            "/orderDigest",
            "/result/phase",
            "/result/auditRef",
        ] {
            let mut damaged = record.clone();
            *damaged.pointer_mut(field).unwrap() = Value::Null;
            assert_eq!(
                lookup(&[order.clone(), json!([damaged])]),
                "UNKNOWN",
                "{field}"
            );
        }
    }

    #[test]
    fn answer_limits_are_in_utf8_bytes_and_exclude_authority() {
        let mut answer = json!({
            "changes": [{"file":"src/pager.ts","content":"あ".repeat(21845)+"a"}],
            "criteria":[],"unresolved":["要確認"]
        });
        assert!(valid_answer(&answer));
        answer["changes"][0]["content"] = json!("あ".repeat(21846));
        assert!(!valid_answer(&answer));
        answer["changes"] = json!([]);
        answer["verified"] = json!(true);
        assert!(!valid_answer(&answer));
    }
}
