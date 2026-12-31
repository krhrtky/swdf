pub(crate) mod outcome;

use crate::{
    authority::{Authority, contradiction},
    candidate::{Candidate, validate_profile},
    digest,
    factory::Client,
    gate::covered,
    governance::number,
    integrity::measure,
    key_of,
    ledger::Ledger,
    order,
};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Stage {
    Adoption,
    Approval,
    Admission,
    Job,
    Outcome,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Status {
    Ready,
    Wait,
    Blocked,
    Unknown,
    Closed,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Actor {
    Maintainer,
    Host,
    Requester,
    Authorizer,
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Code {
    Qualification,
    PendingOperation,
    Expired,
    Revoked,
    OrderRequired,
    InvalidOrder,
    KeyConflict,
    Held,
    Defer,
    Escalate,
    Decline,
    Contradiction,
    FileNotAllowed,
    SelfModification,
    BaseMismatch,
    ProfileMismatch,
    NotReproduced,
    Regression,
    Busy,
    EvidenceUnavailable,
    SignaturePending,
    ApprovalRejected,
    PlanMismatch,
    Claimed,
    CauseLimit,
    Processed,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Action {
    Stop,
    Reconcile,
    Renew,
    Fetch,
    AddOrder,
    ReviseOrder,
    CheckExisting,
    ReviewPrevious,
    AddEvidence,
    DecideConflict,
    Decline,
    ReviseAc,
    ReviseScope,
    MaintenancePr,
    Rebase,
    ReviewProfile,
    ReviewExample,
    Defer,
    WaitForSlot,
    Review,
    Decide,
    Request,
    Admit,
    ReviewLimit,
    Close,
    Submit,
}

#[derive(PartialEq)]
pub(crate) struct Finding {
    pub(crate) code: Code,
    subject: String,
}

impl Finding {
    pub(crate) fn new(code: Code) -> Self {
        Self {
            code,
            subject: "order".into(),
        }
    }

    pub(crate) fn at(mut self, subject: &str) -> Self {
        self.subject = subject.into();
        self
    }
}

struct Advice {
    status: Status,
    action: Action,
    actor: Actor,
    trigger: &'static str,
}

impl Advice {
    fn new(status: Status, action: Action, actor: Actor, trigger: &'static str) -> Self {
        Self {
            status,
            action,
            actor,
            trigger,
        }
    }

    fn next(&self) -> Value {
        json!({"code":self.action,"actor":self.actor,"trigger":self.trigger,
            "message":self.action.message()})
    }
}

impl Action {
    fn message(self) -> &'static str {
        match self {
            Self::Stop => "停止原因を調査し、再認定してください。",
            Self::Reconcile => "発行済みの操作を照会します。",
            Self::Renew => "有効な根拠で再承認してください。",
            Self::Fetch => "保護された原本を再取得します。",
            Self::AddOrder => "対象・基点・受入条件を含む依頼案を追加してください。",
            Self::ReviseOrder => "依頼の形式を見直してください。",
            Self::CheckExisting => "既存の依頼を確認し、変更には新しい ID を使ってください。",
            Self::ReviewPrevious => "旧案件の完了と失効を確認してください。",
            Self::AddEvidence => "不足している根拠を追加してください。",
            Self::DecideConflict => "判断原則の衝突を解消してください。",
            Self::Decline => "この案を見送り、新しい根拠を待ちます。",
            Self::ReviseAc => "同じ条件の受入基準を統一してください。",
            Self::ReviseScope => {
                "対象ファイルを見直し、範囲の拡大が必要なら保守者に審査を依頼してください。"
            }
            Self::MaintenancePr => "SWDF の通常の保守 PR として審査してください。",
            Self::Rebase => "対象の最新の基点で案を作り直してください。",
            Self::ReviewProfile => "実ファイルとプロファイル・検査計画の対応を審査してください。",
            Self::ReviewExample => "再現条件と失敗例を確認してください。",
            Self::Defer => "基点の回帰を調査してください。",
            Self::WaitForSlot => "実行枠の解放後に再確認します。",
            Self::Review => "計画を確認して署名または却下してください。",
            Self::Decide => "提案の採否を判断してください。",
            Self::Request => "署名を依頼します。",
            Self::Admit => "受付時に原本を再照合します。",
            Self::ReviewLimit => "同じ原因に対する試行を審査してください。",
            Self::Close => "処理済みの記録を確認してください。",
            Self::Submit => "承認済みの依頼を明示的に投入してください。",
        }
    }
}

fn signer(delegated: bool) -> Actor {
    if delegated {
        Actor::Authorizer
    } else {
        Actor::Maintainer
    }
}

impl Code {
    fn guidance(self, delegated: bool) -> (u8, &'static str, &'static str, Advice) {
        use Actor::*;
        use Advice as A;
        use Status::*;
        match self {
            Self::Qualification => (
                0,
                "R15",
                "認定または監視が有効ではありません。",
                A::new(Blocked, Action::Stop, Maintainer, "REQUALIFIED"),
            ),
            Self::PendingOperation => (
                1,
                "R11",
                "操作結果が未確定です。",
                A::new(Wait, Action::Reconcile, Host, "POLL"),
            ),
            Self::Expired => (
                2,
                "R39",
                "期限に達しました。",
                A::new(Blocked, Action::Renew, Maintainer, "NEW_VERSION"),
            ),
            Self::Revoked => (
                2,
                "R14",
                "以前の判断は失効しました。",
                A::new(Blocked, Action::Renew, Maintainer, "NEW_VERSION"),
            ),
            Self::SelfModification => (
                2,
                "R29",
                "SWDF 自身の変更です。",
                A::new(Closed, Action::MaintenancePr, Maintainer, "NONE"),
            ),
            Self::FileNotAllowed => (
                2,
                "R02",
                "変更を許可されていないファイルです。",
                A::new(Blocked, Action::ReviseScope, Requester, "ORDER_REVISED"),
            ),
            Self::BaseMismatch => (
                2,
                "R09",
                "対象の先端と基点が一致しません。",
                A::new(Blocked, Action::Rebase, Requester, "ORDER_REVISED"),
            ),
            Self::KeyConflict => (
                2,
                "R01",
                "同じ識別子に異なる内容が登録されています。",
                A::new(Blocked, Action::CheckExisting, Requester, "NEW_VERSION"),
            ),
            Self::Held => (
                2,
                "R02",
                "旧案件との照合が必要です。",
                A::new(Closed, Action::ReviewPrevious, Maintainer, "NEW_VERSION"),
            ),
            Self::ApprovalRejected => (
                2,
                "R39",
                "この申請は却下されました。",
                A::new(Closed, Action::ReviewPrevious, Maintainer, "NEW_VERSION"),
            ),
            Self::CauseLimit => (
                2,
                "R34",
                "同じ原因での着手上限に達しました。",
                A::new(Blocked, Action::ReviewLimit, Maintainer, "NEW_VERSION"),
            ),
            Self::Processed => (
                2,
                "R35",
                "この候補は処理済みです。",
                A::new(Closed, Action::Close, Host, "NONE"),
            ),
            Self::EvidenceUnavailable => (
                3,
                "R37",
                "判定に必要な事実を確認できません。",
                A::new(Unknown, Action::Fetch, Host, "REFRESH"),
            ),
            Self::OrderRequired => (
                4,
                "R37",
                "依頼案がありません。",
                A::new(Blocked, Action::AddOrder, Requester, "ORDER_ADDED"),
            ),
            Self::InvalidOrder => (
                4,
                "R01",
                "依頼の形式が不正です。",
                A::new(Blocked, Action::ReviseOrder, Requester, "ORDER_REVISED"),
            ),
            Self::Defer => (
                4,
                "R25",
                "提案に必要な根拠が不足しています。",
                A::new(Blocked, Action::AddEvidence, Requester, "NEW_EVIDENCE"),
            ),
            Self::Escalate => (
                4,
                "R25",
                "判断原則が衝突しています。",
                A::new(Blocked, Action::DecideConflict, Maintainer, "NEW_VERSION"),
            ),
            Self::Decline => (
                4,
                "R25",
                "現時点で採用対象外です。",
                A::new(Closed, Action::Decline, Maintainer, "NEW_EVIDENCE"),
            ),
            Self::Contradiction => (
                4,
                "R02",
                "同じ条件の期待結果が矛盾しています。",
                A::new(Blocked, Action::ReviseAc, Requester, "ORDER_REVISED"),
            ),
            Self::ProfileMismatch => (
                4,
                "R03",
                "基点の実ファイルが式のプロファイルと一致しません。",
                A::new(Blocked, Action::ReviewProfile, Maintainer, "REQUALIFIED"),
            ),
            Self::PlanMismatch => (
                4,
                "R02",
                "検査計画の条件が成立しません。",
                A::new(Blocked, Action::ReviewProfile, Maintainer, "REQUALIFIED"),
            ),
            Self::NotReproduced if delegated => (
                4,
                "R33",
                "基点で不具合を再現できません。",
                A::new(Closed, Action::Decline, Host, "NEW_EVIDENCE"),
            ),
            Self::NotReproduced => (
                4,
                "R03",
                "基点で不具合を再現できません。",
                A::new(Blocked, Action::ReviewExample, Requester, "NEW_EVIDENCE"),
            ),
            Self::Regression => (
                4,
                "R03",
                "基点に既存の回帰があります。",
                A::new(Blocked, Action::Defer, Maintainer, "NEW_EVIDENCE"),
            ),
            Self::Busy | Self::Claimed => (
                5,
                "R34",
                "実行枠を使用中です。",
                A::new(Wait, Action::WaitForSlot, Host, "RELEASE"),
            ),
            Self::SignaturePending => (
                5,
                "R39",
                "署名を待っています。",
                A::new(Wait, Action::Review, signer(delegated), "SIGNATURE"),
            ),
        }
    }
}

pub(crate) fn assess(stage: Stage, delegated: bool, mut issues: Vec<Finding>) -> Value {
    use Code::*;
    issues.sort_by_cached_key(|finding| {
        let (priority, rule, ..) = finding.code.guidance(delegated);
        (
            priority,
            rule,
            json!(finding.code).to_string(),
            finding.subject.clone(),
        )
    });
    issues.dedup();
    let advice = match issues.first() {
        Some(issue) => issue.code.guidance(delegated).3,
        None => match stage {
            Stage::Adoption => {
                Advice::new(Status::Ready, Action::Decide, signer(delegated), "ADOPTED")
            }
            Stage::Approval => {
                Advice::new(Status::Ready, Action::Request, Actor::Host, "REQUESTED")
            }
            Stage::Admission => Advice::new(Status::Ready, Action::Admit, Actor::Host, "ADMITTED"),
            Stage::Job | Stage::Outcome => {
                unreachable!("job state is projected from its audit record")
            }
        },
    };
    let diagnostics: Vec<_> = issues.iter().map(|issue| {
        let (_,rule,fact,action) = issue.code.guidance(delegated);
        json!({"code":issue.code,"rule":rule,"subject":issue.subject,"message":fact,"action":action.action})
    }).collect();
    let mut unchecked = Vec::new();
    if issues.iter().any(|issue| {
        matches!(
            issue.code,
            SelfModification
                | FileNotAllowed
                | BaseMismatch
                | InvalidOrder
                | OrderRequired
                | KeyConflict
                | PlanMismatch
        ) || issue.code == EvidenceUnavailable
            && matches!(
                issue.subject.as_str(),
                "target" | "base" | "git" | "ledger" | "order"
            )
    }) {
        unchecked.push("BASE_EXPRESSION");
    }
    if stage == Stage::Adoption
        || issues
            .iter()
            .any(|f| f.code == EvidenceUnavailable && f.subject == "reproduction")
    {
        unchecked.push("REPRODUCTION");
    }
    if stage == Stage::Adoption {
        unchecked.push("APPROVAL_PLAN");
    }
    json!({
        "source": if delegated { "delegation" } else { "individual" },
        "stage":stage, "status":advice.status, "nextAction":advice.next(),
        "canRequestApproval":stage == Stage::Approval && advice.status == Status::Ready,
        "canAdmit":stage == Stage::Admission && advice.status == Status::Ready,
        "diagnostics":diagnostics,"unchecked":unchecked,
    })
}

pub(crate) fn inspect(
    candidate: &Candidate,
    config: &Value,
    order: &Value,
    base: Option<&str>,
) -> Vec<Finding> {
    use Code::*;
    if !crate::valid("order", order) || order["target"] == "HEAD" {
        return vec![Finding::new(InvalidOrder)];
    }
    if config["factoryRepo"] == order["repo"] {
        return vec![Finding::new(SelfModification).at("repo")];
    }
    if order["repo"] != config["repo"] || order["target"] != config["target"] {
        return vec![Finding::new(EvidenceUnavailable).at("target")];
    }
    let mut issues: Vec<_> = contradiction(order)
        .map(|id| Finding::new(Contradiction).at(&id))
        .into_iter()
        .collect();
    let Some(allow) = config["allow"].as_array() else {
        issues.push(Finding::new(EvidenceUnavailable).at("target"));
        return issues;
    };
    for file in crate::governance::array(&order["files"]) {
        if !allow.contains(file) {
            issues.push(Finding::new(FileNotAllowed).at(file.as_str().unwrap_or_default()));
        }
    }
    if issues.iter().any(|issue| issue.code == FileNotAllowed) {
        return issues;
    }
    if !covered(order, config) || validate_profile(order, config, &config["profile"]).is_err() {
        issues.push(Finding::new(PlanMismatch).at("profile"));
        return issues;
    }
    match base {
        None => issues.push(Finding::new(EvidenceUnavailable).at("base")),
        Some(sha) if order["base"] != sha => issues.push(Finding::new(BaseMismatch).at("base")),
        Some(_) => match candidate.mismatches(order) {
            Ok(files) => issues.extend(
                files
                    .into_iter()
                    .map(|file| Finding::new(ProfileMismatch).at(file)),
            ),
            Err(_) => issues.push(Finding::new(EvidenceUnavailable).at("git")),
        },
    }
    issues
}

fn prerequisites(
    auth: &Authority<'_>,
    order: &Value,
    expires_at: u64,
    issues: &mut Vec<Finding>,
) -> Result<Value> {
    let live = match auth.health_snapshot() {
        Ok(live) if !live.is_null() => live,
        Ok(_) => {
            issues.push(Finding::new(Code::Qualification).at("qualification"));
            Value::Null
        }
        Err(_) => {
            issues.push(Finding::new(Code::EvidenceUnavailable).at("qualification"));
            Value::Null
        }
    };
    if !auth.ledger.get("revoked", &key_of(order))?.is_null()
        || auth.gov().material(order)?.is_null()
    {
        issues.push(Finding::new(Code::Revoked));
    }
    if (auth.clock)() >= expires_at {
        issues.push(Finding::new(Code::Expired).at("expiresAt"));
    }
    Ok(live)
}

fn approval_findings(auth: &Authority<'_>, order: &Value, delegated: bool) -> Result<Vec<Finding>> {
    let key = key_of(order);
    let entry = auth.ledger.last("individualRequest", &key)?;
    let request = if delegated {
        auth.ledger.get("signatureRequest", &key)?
    } else {
        entry["data"].clone()
    };
    if !delegated {
        match entry["state"].as_str() {
            Some("REJECTED") => return Ok(vec![Finding::new(Code::ApprovalRejected)]),
            Some("EXPIRED") => return Ok(vec![Finding::new(Code::Expired)]),
            Some("BASE_MISMATCH") => return Ok(vec![Finding::new(Code::BaseMismatch).at("base")]),
            _ => {}
        }
    }
    let pending = !request.is_null() && (delegated || entry["state"] == "PENDING");
    let material = auth.gov().material(order)?;
    let mut issues = Vec::new();
    let expiry = if pending {
        number(&request["expiresAt"])
    } else {
        material["proposal"]["observation"]["deadline"]
            .as_u64()
            .unwrap_or(u64::MAX)
    };
    let live = prerequisites(auth, order, expiry, &mut issues)?;
    if !issues.is_empty() {
        return Ok(issues);
    }
    let Ok(previous) = auth.previous(order) else {
        return Ok(vec![Finding::new(Code::Held).at("previous")]);
    };
    if !delegated && auth.gov().superseded(order)? {
        return Ok(vec![Finding::new(Code::Revoked).at("proposal")]);
    }
    if pending
        && !delegated
        && entry["targetVersion"] != auth.ledger.last("targetEvidence", &auth.scope())?["version"]
    {
        return Ok(vec![Finding::new(Code::BaseMismatch).at("base")]);
    }
    if !pending {
        let end = expiry.min(number(&live["q"]["expiresAt"]));
        if auth
            .draft_with_health(order, end, &previous, &live)
            .is_err()
        {
            return Ok(vec![Finding::new(Code::PlanMismatch).at("plan")]);
        }
        let check = auth.ledger.last("individualCheck", &key)?;
        let code = match (
            check["orderDigest"] == digest(order),
            check["code"].as_str(),
        ) {
            (true, Some("NOT_REPRODUCED")) => Code::NotReproduced,
            (true, Some("REGRESSION")) => Code::Regression,
            _ => Code::EvidenceUnavailable,
        };
        issues.push(Finding::new(code).at("reproduction"));
        return Ok(issues);
    }
    let draft = if delegated {
        auth.draft_with_health(order, expiry, &previous, &live)
            .and_then(|d| crate::autonomy::bind_approval(auth, d))
    } else {
        auth.automatic_plan(order, expiry, &live)
    };
    if draft.as_ref().ok() != Some(&request)
        || (!delegated && entry["reference"] != digest(&request))
    {
        issues.push(Finding::new(Code::Revoked).at("request"));
    } else {
        issues.push(Finding::new(Code::SignaturePending));
    }
    Ok(issues)
}

fn admission_findings(
    auth: &Authority<'_>,
    order: &Value,
    approval: &Value,
) -> Result<Vec<Finding>> {
    let key = key_of(order);
    let db = auth.ledger;
    let scope = auth.scope();
    let delegated = approval["type"] == "delegatedApproval";
    let mut issues = Vec::new();
    let live = prerequisites(auth, order, number(&approval["expiresAt"]), &mut issues)?;
    let active = db.active(&scope)?;
    let slot = db.last("slot", &scope)?;
    if !active.is_null() || (!slot["key"].is_null() && slot["key"] != key) {
        issues.push(
            Finding::new(if active["pending"].is_null() {
                Code::Busy
            } else {
                Code::PendingOperation
            })
            .at("slot"),
        );
    }
    if delegated {
        if auth.approval(order).is_err() || db.get("ready", &key)? != approval["selectionRef"] {
            issues.push(Finding::new(Code::Revoked));
        }
    } else if approval["start"] == "onApproval" {
        if db.individual_queue(&scope)?[0]["key"] != key
            && active.is_null()
            && slot["key"].is_null()
        {
            issues.push(Finding::new(Code::Busy).at("queue"));
        }
        if db.last("individualProbe", &key)? == false {
            issues.push(Finding::new(Code::EvidenceUnavailable).at("remote"));
        }
        let ready = db.get("individualReady", &key)?;
        if auth.gov().superseded(order)? {
            issues.push(Finding::new(Code::Revoked).at("proposal"));
        }
        if ready["targetVersion"] != db.last("targetEvidence", &scope)?["version"] {
            issues.push(Finding::new(Code::BaseMismatch).at("base"));
        }
        if ready["orderDigest"] != digest(order) || ready["approval"] != digest(approval) {
            issues.push(Finding::new(Code::EvidenceUnavailable).at("approval"));
        }
    }
    if !live.is_null() && !issues.iter().any(|f| f.code == Code::Revoked) {
        let plan = &approval["plan"];
        let measured = measure(auth.config, &auth.gov().material(order)?)?;
        if approval["mode"] != auth.config["mode"]
            || plan["qualification"] != live["q"]
            || plan["profileDigest"] != digest(auth.config)
            || measured["configDigest"] != live["q"]["configDigest"]
            || measured["inputs"] != plan["inputs"]
            || measured["revision"] != approval["revision"]
            || crate::candidate::validate_plan(order, plan, &auth.config["profile"]).is_err()
        {
            issues.push(Finding::new(Code::Revoked).at("plan"));
        }
    }
    Ok(issues)
}

impl Client<'_> {
    pub fn diagnose(&self, principal: &str, raw_order: &str) -> Result<Value> {
        let Some(order) = order::parse(raw_order) else {
            return Ok(assess(
                Stage::Adoption,
                false,
                vec![Finding::new(Code::InvalidOrder)],
            ));
        };
        let key = key_of(&order);
        self.access(principal, &key)?;
        Ok(self.read_assessment(&key, Some(&order)))
    }

    pub fn readiness(&self, principal: &str, key: &str) -> Result<Value> {
        self.access(principal, key)?;
        Ok(self.read_assessment(key, None))
    }

    pub(crate) fn read_assessment(&self, key: &str, supplied: Option<&Value>) -> Value {
        let f = self.0;
        let read = || -> Result<Value> {
            let db = Ledger::read_only(Path::new(
                f.config["runtime"]["vault"].as_str().context("VAULT")?,
            ))?;
            let now = f.services.now();
            let auth = Authority {
                ledger: &db,
                clock: &|| now,
                ..f.auth()
            };
            db.snapshot(|| self.assessment(&auth, key, supplied))
        };
        read().unwrap_or_else(|_| {
            assess(
                Stage::Adoption,
                false,
                vec![Finding::new(Code::EvidenceUnavailable).at("ledger")],
            )
        })
    }

    fn assessment(
        &self,
        auth: &Authority<'_>,
        key: &str,
        supplied: Option<&Value>,
    ) -> Result<Value> {
        let db = auth.ledger;
        let job = db.load(key)?;
        let now = (auth.clock)();
        let clash = || {
            assess(
                Stage::Adoption,
                false,
                vec![Finding::new(Code::KeyConflict)],
            )
        };
        if !job.is_null() {
            if supplied.is_some_and(|order| job["order"] != *order) {
                return Ok(clash());
            }
            return outcome::assess(auth, &job, now);
        }
        let decision = auth.gov().decision_for(key)?;
        let assignment = db.get("assignment", key)?;
        let delegated = !assignment.is_null();
        let existing = if delegated {
            &assignment["decision"]["order"]
        } else {
            &decision["order"]
        };
        let order = supplied.unwrap_or(existing);
        if order.is_null() {
            return Ok(assess(
                Stage::Adoption,
                false,
                vec![Finding::new(Code::OrderRequired)],
            ));
        }
        if !existing.is_null() && existing != order {
            return Ok(clash());
        }
        let approval = auth.signed_approval(order)?;
        if !approval.is_null() && approval["order"] != *order {
            return Ok(clash());
        }
        let evidence = db.last("targetEvidence", &auth.scope())?;
        let observed = number(&evidence["at"]);
        let trusted = observed > 0
            && now >= observed
            && now - observed < 60
            && evidence["configDigest"] == digest(auth.config);
        let mut issues = inspect(
            &self.0.candidate,
            auth.config,
            order,
            evidence["base"].as_str().filter(|_| trusted),
        );
        let stage = if !approval.is_null() {
            issues.extend(admission_findings(auth, order, &approval)?);
            Stage::Admission
        } else if !decision.is_null() {
            issues.extend(approval_findings(auth, order, delegated)?);
            Stage::Approval
        } else {
            Stage::Adoption
        };
        let mut result = assess(stage, delegated, issues);
        if stage == Stage::Admission
            && !delegated
            && approval.get("start").is_none()
            && result["canAdmit"] == true
        {
            result["nextAction"] =
                Advice::new(Status::Ready, Action::Submit, Actor::Requester, "ADMITTED").next();
        }
        result["key"] = key.into();
        result["orderDigest"] = digest(order).into();
        if !decision.is_null() {
            let draft = db.last("orderDraft", &crate::governance::key(&decision))?;
            result["proposal"] = json!({"id":decision["id"],"version":decision["version"]});
            if !draft.is_null() && draft["orderDigest"] == result["orderDigest"] {
                result["draftRef"] = draft["reference"].clone();
            }
        }
        Ok(result)
    }
}
