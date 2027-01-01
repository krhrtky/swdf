use std::collections::BTreeSet;

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use crate::{
    contract::{
        CriterionIssue, criteria_issues, hash, healthy, require_current, valid_order,
        verify_approval,
    },
    quint::{V, readiness::State},
};

pub struct Current<'a> {
    pub now: u64,
    pub generation: u64,
    pub epoch: u64,
    pub base: &'a str,
    pub revision: &'a str,
    pub revoked: bool,
    pub owner_limit: u64,
    pub observation_deadline: u64,
    pub health: &'a Value,
}

impl Current<'_> {
    fn check(&self, data: &Value) -> Result<()> {
        require_current(data, self.now, self.generation, self.revoked)?;
        let order = &data["order"];
        let plan = &data["plan"];
        let qualification = &plan["qualification"];
        ensure!(order["base"] == self.base, "BASE_MISMATCH");
        ensure!(
            data["revision"] == self.revision && plan["epoch"] == self.epoch,
            "STALE"
        );
        ensure!(
            self.health["now"] == self.now && healthy(order, qualification, self.health),
            "QUALIFICATION"
        );
        if data["start"] == "onApproval" {
            let limit = self
                .owner_limit
                .min(self.observation_deadline)
                .min(qualification["expiresAt"].as_u64().unwrap());
            ensure!(data["expiresAt"] == limit, "EXPIRY_MISMATCH");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Manual,
    Queue,
    Existing,
}

pub fn register(
    envelope: &Value,
    key: &[u8],
    request: &Value,
    current: &Current<'_>,
    registered: Option<&Value>,
) -> Result<Registration> {
    verify_approval(envelope, key)?;
    let data = &envelope["data"];
    ensure!(request == data, "REQUEST_MISMATCH");
    if let Some(previous) = registered {
        ensure!(previous == envelope, "KEY_CONFLICT");
        return Ok(Registration::Existing);
    }
    current.check(data)?;
    Ok(if data["start"] == "onApproval" {
        Registration::Queue
    } else {
        Registration::Manual
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Free,
    Busy,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Manual,
    Scan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Admit,
    AwaitSubmission,
    WaitForSlot,
    Reconcile,
}

pub fn admit(
    envelope: &Value,
    key: &[u8],
    current: &Current<'_>,
    trigger: Trigger,
    slot: Slot,
) -> Result<Admission> {
    verify_approval(envelope, key)?;
    let data = &envelope["data"];
    current.check(data)?;
    if trigger == Trigger::Scan && data.get("start").is_none() {
        return Ok(Admission::AwaitSubmission);
    }
    Ok(match slot {
        Slot::Pending => Admission::Reconcile,
        Slot::Busy => Admission::WaitForSlot,
        Slot::Free => Admission::Admit,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Proposed,
    Adopted,
    SignatureRequested,
    AwaitingSubmission,
    Approved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Finding {
    Stopped,
    Pending,
    Expired,
    Revoked,
    KeyConflict,
    Held,
    SelfModification,
    FileNotAllowed,
    Moved,
    ProfileMismatch,
    Regression,
    NotReproduced,
    Unavailable,
    InvalidOrder,
    MissingOrder,
    Contradiction,
    Decline,
    Defer,
    Escalate,
    Busy,
    SignaturePending,
    ManualSubmission,
}

pub struct Head<'a> {
    pub base: &'a str,
    pub observed_at: u64,
    pub config_matches: bool,
}

pub struct Facts<'a> {
    pub proposal: &'a str,
    pub version: u64,
    pub visible: bool,
    pub stage: Stage,
    pub order: Option<&'a Value>,
    pub repo: u64,
    pub target: &'a str,
    pub factory_repo: u64,
    pub allowed_files: &'a [&'a str],
    pub head: Option<Head<'a>>,
    pub now: u64,
    pub next_at: Option<u64>,
    pub findings: &'a [Finding],
    pub profile_checked: bool,
    pub reproduction_checked: bool,
    pub plan_checked: bool,
}

type Reasons = BTreeSet<(Finding, String)>;

fn before_inspection(facts: &Facts<'_>) -> Reasons {
    use Finding::*;
    let mut reasons = Reasons::new();
    for &finding in facts.findings {
        reasons.insert((finding, facts.proposal.to_owned()));
    }
    let Some(order) = facts.order else {
        reasons.insert((MissingOrder, facts.proposal.to_owned()));
        return reasons;
    };
    if !valid_order(order) {
        reasons.insert((InvalidOrder, "order".to_owned()));
        return reasons;
    }
    if order["repo"] == facts.factory_repo {
        reasons.insert((SelfModification, "repo".to_owned()));
    } else if order["repo"] != facts.repo || order["target"] != facts.target {
        reasons.insert((Unavailable, "target".to_owned()));
    }
    match &facts.head {
        Some(head)
            if head.config_matches
                && facts
                    .now
                    .checked_sub(head.observed_at)
                    .is_some_and(|age| age < 60) =>
        {
            if head.base != order["base"] {
                reasons.insert((Moved, "base".to_owned()));
            }
        }
        _ => {
            reasons.insert((Unavailable, "base".to_owned()));
        }
    }
    for file in order["files"].as_array().unwrap() {
        let name = file.as_str().unwrap();
        if !facts.allowed_files.contains(&name) {
            reasons.insert((FileNotAllowed, name.to_owned()));
        }
    }
    reasons.extend(criteria_issues(order).into_iter().map(|issue| match issue {
        CriterionIssue::Duplicate(id) => (InvalidOrder, id.to_owned()),
        CriterionIssue::Contradiction(id) => (Contradiction, id.to_owned()),
    }));
    reasons
}

fn inspection_fact(finding: Finding, subject: &str) -> Option<V> {
    use Finding::*;
    Some(V::from(match finding {
        Stopped => "stop",
        Pending => "pending",
        Expired => "expired",
        KeyConflict => "collision",
        Held => "held",
        SelfModification => "self",
        FileNotAllowed => "scope",
        Moved => "moved",
        ProfileMismatch => "expression",
        Regression => "regression",
        NotReproduced => "fixed",
        Unavailable if matches!(subject, "target" | "base") => subject,
        Unavailable => "unavailable",
        InvalidOrder => "malformed",
        MissingOrder => "missing",
        Contradiction => "conflict",
        Decline => "decline",
        Defer => "defer",
        Escalate => "escalate",
        Busy => "busy",
        Revoked | SignaturePending | ManualSubmission => return None,
    }))
}

fn inspection_permitted(reasons: &Reasons) -> bool {
    let facts = reasons
        .iter()
        .filter_map(|(finding, subject)| inspection_fact(*finding, subject))
        .collect();
    State {
        facts: V::op("Set", facts),
        ..State::default()
    }
    .may_inspect()
    .truth()
}

pub fn may_inspect(facts: &Facts<'_>) -> bool {
    facts.visible && inspection_permitted(&before_inspection(facts))
}

struct Advice {
    rule: &'static str,
    reason: &'static str,
    status: &'static str,
    action: &'static str,
    actor: &'static str,
    trigger: &'static str,
    message: &'static str,
}

impl Finding {
    fn priority(self) -> u8 {
        use Finding::*;
        match self {
            Stopped => 0,
            Pending => 1,
            Expired | Revoked | KeyConflict | Held | SelfModification | FileNotAllowed | Moved
            | ProfileMismatch | Regression | NotReproduced => 2,
            Unavailable => 3,
            InvalidOrder | MissingOrder | Contradiction | Decline | Defer | Escalate => 4,
            Busy | SignaturePending | ManualSubmission => 5,
        }
    }

    #[rustfmt::skip]
    fn advice(self) -> Advice {
        use Finding::*;
        let (rule,reason,status,action,actor,trigger,message) = match self {
            Stopped => ("R15","QUALIFICATION","BLOCKED","STOP","maintainer","REQUALIFIED","停止原因を調査し、再認定してください。"),
            Pending => ("R11","PENDING_OPERATION","WAIT","RECONCILE","host","POLL","送信済みの操作を照会します。"),
            Revoked => ("R14","REVOKED","BLOCKED","RENEW","maintainer","NEW_VERSION","取消しを確認し、新しい承認を用意してください。"),
            Expired => ("R39","EXPIRED","BLOCKED","RENEW","maintainer","NEW_VERSION","期限切れのため新しい承認が必要です。"),
            KeyConflict => ("R01","KEY_CONFLICT","BLOCKED","CHECK_EXISTING","requester","NEW_VERSION","既存案件と異なる依頼です。案件キーを確認してください。"),
            Held => ("R01","HELD","CLOSED","REVIEW_PREVIOUS","maintainer","NEW_VERSION","停止した既存案件を確認してください。"),
            SelfModification => ("R02","SELF_MODIFICATION","CLOSED","MAINTENANCE_PR","maintainer","NONE","工場自身の変更は保守用 PR で審査してください。"),
            FileNotAllowed => ("R02","FILE_NOT_ALLOWED","BLOCKED","REVISE_SCOPE","requester","ORDER_REVISED","許可されたファイルに変更範囲を限定してください。"),
            Moved => ("R02","BASE_MISMATCH","BLOCKED","REBASE","requester","ORDER_REVISED","最新の基点で依頼を見直してください。"),
            ProfileMismatch => ("R02","PROFILE_MISMATCH","BLOCKED","REVIEW_PROFILE","maintainer","REQUALIFIED","対象の式とプロファイルを再確認してください。"),
            Regression => ("R03","REGRESSION","BLOCKED","DEFER","maintainer","NEW_EVIDENCE","既存の回帰不良を調査してください。"),
            NotReproduced => ("R03","NOT_REPRODUCED","BLOCKED","REVIEW_EXAMPLE","requester","NEW_EVIDENCE","基点での再現条件を見直してください。"),
            Unavailable => ("R37","EVIDENCE_UNAVAILABLE","UNKNOWN","FETCH","host","REFRESH","必要な原本を再取得します。"),
            MissingOrder => ("R01","ORDER_REQUIRED","BLOCKED","ADD_ORDER","requester","ORDER_ADDED","依頼案を追加してください。"),
            InvalidOrder => ("R01","INVALID_ORDER","BLOCKED","REVISE_ORDER","requester","ORDER_REVISED","依頼の形式を修正してください。"),
            Contradiction => ("R01","CONTRADICTION","BLOCKED","REVISE_AC","requester","ORDER_REVISED","矛盾した受入条件を修正してください。"),
            Decline => ("R25","DECLINE","CLOSED","DECLINE","maintainer","NEW_EVIDENCE","不採用の理由と再検討条件を確認してください。"),
            Defer => ("R25","DEFER","BLOCKED","ADD_EVIDENCE","requester","NEW_EVIDENCE","根拠を追加してください。"),
            Escalate => ("R25","ESCALATE","BLOCKED","DECIDE_CONFLICT","maintainer","NEW_VERSION","原則の衝突について判断してください。"),
            Busy => ("R39","BUSY","WAIT","WAIT_FOR_SLOT","host","RELEASE","実行枠の解放後に再照合します。"),
            ManualSubmission => ("R39","MANUAL_SUBMISSION","WAIT","SUBMIT","maintainer","SUBMITTED","この承認には明示投入が必要です。"),
            SignaturePending => ("R39","SIGNATURE_PENDING","WAIT","REVIEW","maintainer","SIGNATURE","計画を確認して署名または却下してください。"),
        };
        Advice { rule, reason, status, action, actor, trigger, message }
    }
}

pub fn diagnose(facts: &Facts<'_>) -> Value {
    if !facts.visible {
        return json!({"stage":"REDACTED","status":"REDACTED","canRequestApproval":false,"canAdmit":false,
            "diagnostics":[],"unchecked":[]});
    }
    let mut reasons = before_inspection(facts);
    let profile_checked = facts.profile_checked && inspection_permitted(&reasons);
    let mut unchecked = Vec::new();
    if !profile_checked {
        unchecked.push("BASE_EXPRESSION");
    }
    if !profile_checked || !facts.reproduction_checked {
        unchecked.push("REPRODUCTION");
    }
    if !profile_checked || !facts.plan_checked {
        unchecked.push("APPROVAL_PLAN");
    }
    if reasons.iter().all(|(r, _)| r.priority() == 5)
        && (!profile_checked || (facts.stage != Stage::Proposed && !unchecked.is_empty()))
    {
        reasons.insert((Finding::Unavailable, facts.proposal.to_owned()));
    }
    if facts.stage == Stage::AwaitingSubmission {
        reasons.insert((Finding::ManualSubmission, facts.proposal.to_owned()));
    }
    if facts.stage == Stage::SignatureRequested {
        reasons.insert((Finding::SignaturePending, facts.proposal.to_owned()));
    }
    let (stage, action, actor, trigger, message) = match facts.stage {
        Stage::Proposed => (
            "ADOPTION",
            "DECIDE",
            "maintainer",
            "ADOPTED",
            "提案を採用するか判断してください。",
        ),
        Stage::Adopted | Stage::SignatureRequested => (
            "APPROVAL",
            "REQUEST",
            "host",
            "REQUESTED",
            "保守者の署名を申請できます。",
        ),
        Stage::AwaitingSubmission | Stage::Approved => (
            "ADMISSION",
            "ADMIT",
            "host",
            "ADMITTED",
            "受付時に条件を再確認します。",
        ),
    };
    let mut reasons = reasons.into_iter().collect::<Vec<_>>();
    reasons.sort_by_key(|(r, _)| {
        let a = r.advice();
        (r.priority(), a.rule, a.reason)
    });
    let primary = reasons.first().map(|(r, _)| r.advice());
    let (status, action, actor, trigger, message) = match primary {
        Some(a) => (a.status, a.action, a.actor, a.trigger, a.message),
        None => ("READY", action, actor, trigger, message),
    };
    let diagnostics: Vec<_> = reasons
        .into_iter()
        .map(|(r, subject)| {
            let a = r.advice();
            json!({
                "code": a.reason,
                "rule": a.rule,
                "subject": subject,
                "message": a.message,
                "action": a.action
            })
        })
        .collect();
    let mut result = json!({
        "proposal":{"id":facts.proposal,"version":facts.version},
        "source":"individual","stage":stage,"status":status,
        "canRequestApproval":stage=="APPROVAL" && status=="READY",
        "canAdmit":stage=="ADMISSION" && status=="READY",
        "nextAction":{"code":action,"actor":actor,"trigger":trigger,"message":message},
        "diagnostics":diagnostics, "unchecked":unchecked,
    });
    if let Some(at) = facts
        .next_at
        .filter(|_| matches!(trigger, "POLL" | "RELEASE" | "REFRESH"))
    {
        result["nextAction"]["nextAt"] = json!(at);
    }
    if let Some(order) = facts.order.filter(|order| valid_order(order)) {
        result["orderDigest"] = json!(hash(order));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{canonical, parse};
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    fn example() -> Value {
        parse(include_bytes!("../verification/fixtures/example.json")).unwrap()
    }

    fn facts(order: &Value) -> Facts<'_> {
        Facts {
            proposal: "PAGER",
            version: 2,
            visible: true,
            stage: Stage::Proposed,
            order: Some(order),
            repo: 101,
            target: "main",
            factory_repo: 999,
            allowed_files: &["src/pager.ts"],
            head: Some(Head {
                base: order["base"].as_str().unwrap(),
                observed_at: 100,
                config_matches: true,
            }),
            now: 159,
            next_at: None,
            findings: &[],
            profile_checked: true,
            reproduction_checked: true,
            plan_checked: true,
        }
    }

    #[test]
    fn a55_a58_only_the_appropriate_stage_can_be_ready() {
        let snapshot = example();
        let mut f = facts(&snapshot["order"]);
        f.order = None;
        assert!(!may_inspect(&f));
        assert_eq!(diagnose(&f)["diagnostics"][0]["code"], "ORDER_REQUIRED");
        f.order = Some(&snapshot["order"]);
        for (stage, name, status, request, admit) in [
            (Stage::Proposed, "ADOPTION", "READY", false, false),
            (Stage::Adopted, "APPROVAL", "READY", true, false),
            (Stage::SignatureRequested, "APPROVAL", "WAIT", false, false),
            (Stage::AwaitingSubmission, "ADMISSION", "WAIT", false, false),
            (Stage::Approved, "ADMISSION", "READY", false, true),
        ] {
            f.stage = stage;
            let result = diagnose(&f);
            assert_eq!(result, diagnose(&f));
            assert_eq!(result["stage"], name);
            assert_eq!(result["status"], status);
            assert_eq!(result["canRequestApproval"], request);
            assert_eq!(result["canAdmit"], admit);
        }
        f.plan_checked = false;
        let result = diagnose(&f);
        assert_eq!(result["canAdmit"], false);
        assert_eq!(result["unchecked"], json!(["APPROVAL_PLAN"]));
    }

    #[test]
    fn a56_a57_unapproved_files_or_factory_repository_prevent_inspection() {
        let mut order = example()["order"].take();
        let mut conflicting = order["criteria"][0].clone();
        conflicting["id"] = json!("AC-2");
        conflicting["then"] = json!("true を返す");
        order["criteria"][1] = conflicting;
        let f = facts(&order);
        assert_eq!(diagnose(&f)["diagnostics"][0]["code"], "CONTRADICTION");
        let order = example()["order"].take();
        let mut f = facts(&order);
        f.allowed_files = &[];
        assert!(!may_inspect(&f));
        assert_eq!(diagnose(&f)["nextAction"]["code"], "REVISE_SCOPE");
        f.allowed_files = &["src/pager.ts"];
        assert!(may_inspect(&f));
        f.findings = &[Finding::ProfileMismatch];
        assert_eq!(diagnose(&f)["diagnostics"][0]["code"], "PROFILE_MISMATCH");
        f.factory_repo = 101;
        f.findings = &[];
        assert!(!may_inspect(&f));
        assert_eq!(diagnose(&f)["nextAction"]["code"], "MAINTENANCE_PR");
    }

    #[test]
    fn a64_denied_or_stale_head_cannot_authorize_a_git_read() {
        let order = example()["order"].take();
        let mut f = facts(&order);
        assert!(may_inspect(&f));
        for now in [99, 160] {
            f.now = now;
            assert!(!may_inspect(&f));
            assert_eq!(diagnose(&f)["status"], "UNKNOWN");
        }
        f.now = 159;
        f.target = "release";
        assert!(!may_inspect(&f));
        f.target = "main";
        f.head = None;
        assert!(!may_inspect(&f));
        f.visible = false;
        let hidden = diagnose(&f);
        assert_eq!(hidden["status"], "REDACTED");
        f.order = None;
        assert_eq!(hidden, diagnose(&f));
        assert!(!may_inspect(&f));
    }

    #[test]
    fn f14_host_requests_the_signature_then_the_maintainer_reviews_it() {
        let feature = include_str!("../domain/features/03-admission.feature");
        let examples = feature
            .split_once("@F14")
            .unwrap()
            .1
            .split_once("@F15")
            .unwrap()
            .0;
        let rows = examples
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('|'));
        let order = example()["order"].take();
        let mut f = facts(&order);
        for (stage, when, actor, label, request, allowed) in [
            (Stage::Adopted, "署名申請前", "host", "ホスト", true, "可能"),
            (
                Stage::SignatureRequested,
                "署名申請後",
                "maintainer",
                "保守者",
                false,
                "不可",
            ),
        ] {
            assert!(rows.clone().any(|row| {
                row.trim_matches('|')
                    .split('|')
                    .map(str::trim)
                    .eq([when, label, allowed])
            }));
            f.stage = stage;
            let result = diagnose(&f);
            assert_eq!(result, diagnose(&f));
            assert_eq!(result["stage"], "APPROVAL");
            assert_eq!(result["nextAction"]["actor"], actor);
            assert_eq!(result["canRequestApproval"], request);
        }
    }

    #[test]
    fn r38_schedule_belongs_only_to_the_visible_host_action() {
        let order = example()["order"].take();
        let mut f = facts(&order);
        f.stage = Stage::Approved;
        f.findings = &[Finding::Pending];
        assert!(diagnose(&f)["nextAction"].get("nextAt").is_none());
        f.next_at = Some(459);
        for (reason, action) in &[
            (Finding::Pending, "RECONCILE"),
            (Finding::Busy, "WAIT_FOR_SLOT"),
            (Finding::Unavailable, "FETCH"),
        ] {
            f.findings = std::slice::from_ref(reason);
            let result = diagnose(&f);
            assert_eq!(result["nextAction"]["code"], *action);
            assert_eq!(result["nextAction"]["nextAt"], 459);
        }
        f.findings = &[Finding::Stopped, Finding::Pending];
        assert!(diagnose(&f)["nextAction"].get("nextAt").is_none());
        f.findings = &[Finding::Pending];
        f.visible = false;
        assert!(diagnose(&f).get("nextAction").is_none());
    }

    #[test]
    fn all_stops_remain_visible_when_reconciliation_is_pending() {
        let order = example()["order"].take();
        let mut f = facts(&order);
        f.stage = Stage::Approved;
        f.findings = &[
            Finding::Expired,
            Finding::Pending,
            Finding::Busy,
            Finding::Unavailable,
            Finding::Stopped,
        ];
        let result = diagnose(&f);
        assert_eq!(result["nextAction"]["code"], "STOP");
        assert_eq!(result["diagnostics"][1]["code"], "PENDING_OPERATION");
        assert_eq!(result["diagnostics"].as_array().unwrap().len(), 5);
        f.findings = &[Finding::Expired, Finding::Pending];
        assert_eq!(diagnose(&f)["nextAction"]["code"], "RECONCILE");
    }

    #[test]
    fn read_only_inspection_and_admission_have_separate_conditions() {
        let order = example()["order"].take();
        let mut f = facts(&order);
        f.stage = Stage::Approved;
        for reason in &[
            Finding::Stopped,
            Finding::Busy,
            Finding::Pending,
            Finding::Expired,
        ] {
            f.findings = std::slice::from_ref(reason);
            assert!(may_inspect(&f));
            let result = diagnose(&f);
            assert_eq!(result["unchecked"], json!([]));
            assert_eq!(result["canAdmit"], false);
        }
        f.findings = &[Finding::Pending, Finding::Unavailable];
        assert!(!may_inspect(&f));
        assert_eq!(diagnose(&f)["unchecked"][0], "BASE_EXPRESSION");
    }

    #[test]
    fn inspection_considers_every_finding_and_preserves_subjects_and_priority() {
        use Finding::*;
        let order = example()["order"].take();
        let mut f = facts(&order);
        f.findings = &[Revoked, SignaturePending, ManualSubmission, Regression];
        assert!(may_inspect(&f));
        assert_eq!(diagnose(&f)["unchecked"], json!([]));

        f.findings = &[Held, Unavailable];
        f.target = "other";
        f.head = None;
        assert!(!may_inspect(&f));
        let result = diagnose(&f);
        assert_eq!(result["status"], "CLOSED");
        assert_eq!(result["nextAction"]["code"], "REVIEW_PREVIOUS");
        assert_eq!(result["unchecked"][0], "BASE_EXPRESSION");
        let subjects: Vec<_> = result["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["code"] == "EVIDENCE_UNAVAILABLE")
            .map(|d| d["subject"].as_str().unwrap())
            .collect();
        assert_eq!(subjects, ["PAGER", "base", "target"]);
    }

    fn fixture() -> (Value, Vec<u8>, Value) {
        let vector = parse(include_bytes!(
            "../verification/fixtures/approval-vector.json"
        ))
        .unwrap();
        let key = STANDARD
            .decode(vector["testPublicKey"].as_str().unwrap())
            .unwrap();
        let mut h = example()["live"]["health"].take();
        h["now"] = json!(1800001199);
        h["monitorAt"] = json!(1800001190);
        (vector["envelope"].clone(), key, h)
    }

    fn current<'a>(data: &'a Value, health: &'a Value) -> Current<'a> {
        Current {
            now: 1800001199,
            generation: 3,
            epoch: 7,
            base: data["order"]["base"].as_str().unwrap(),
            revision: data["revision"].as_str().unwrap(),
            revoked: false,
            owner_limit: 1800001200,
            observation_deadline: 1800009000,
            health,
        }
    }

    #[test]
    fn s06_a59_a62_registration_is_idempotent_and_slot_contention_preserves_the_queue() {
        let (envelope, key, health) = fixture();
        let data = &envelope["data"];
        let c = current(data, &health);
        assert_eq!(
            register(&envelope, &key, data, &c, None).unwrap(),
            Registration::Queue
        );
        assert_eq!(
            register(&envelope, &key, data, &c, Some(&envelope)).unwrap(),
            Registration::Existing
        );
        for (slot, expected) in [
            (Slot::Busy, Admission::WaitForSlot),
            (Slot::Pending, Admission::Reconcile),
            (Slot::Free, Admission::Admit),
        ] {
            assert_eq!(
                admit(&envelope, &key, &c, Trigger::Scan, slot).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn a59_manual_approval_waits_after_restart() {
        let (mut envelope, _, health) = fixture();
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(doc.as_ref()).unwrap();
        let key = pair.public_key().as_ref();
        envelope["data"].as_object_mut().unwrap().remove("start");
        envelope["signature"] = json!(STANDARD.encode(pair.sign(&canonical(&envelope["data"]))));
        let data = &envelope["data"];
        let c = current(data, &health);
        assert_eq!(
            register(&envelope, key, data, &c, None).unwrap(),
            Registration::Manual
        );
        assert_eq!(
            admit(&envelope, key, &c, Trigger::Scan, Slot::Free).unwrap(),
            Admission::AwaitSubmission
        );
        assert_eq!(
            admit(&envelope, key, &c, Trigger::Manual, Slot::Free).unwrap(),
            Admission::Admit
        );
    }

    #[test]
    fn a61_authority_is_rechecked_at_registration_and_before_admission() {
        let (envelope, key, health) = fixture();
        let data = &envelope["data"];
        let c = current(data, &health);
        let mut stale = data.clone();
        stale["mode"] = json!("auto");
        assert!(register(&envelope, &key, &stale, &c, None).is_err());
        for invalid in [
            Current { revoked: true, ..c },
            Current {
                base: "changed",
                ..c
            },
            Current { epoch: 8, ..c },
            Current { generation: 4, ..c },
            Current {
                revision: "stale",
                ..c
            },
            Current {
                now: 1800001200,
                ..c
            },
            Current {
                observation_deadline: 1800001199,
                ..c
            },
            Current {
                health: &Value::Null,
                ..c
            },
        ] {
            assert!(register(&envelope, &key, data, &invalid, None).is_err());
            assert!(admit(&envelope, &key, &invalid, Trigger::Scan, Slot::Free).is_err());
        }
    }
}
