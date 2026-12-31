#[cfg(feature = "typescript")]
use super::{Stage, Status};
use crate::governance::{array, number};
#[cfg(feature = "typescript")]
use crate::{
    authority::Authority,
    factory::Factory,
    governance::{observed_outcome, positive, time},
};
#[cfg(feature = "typescript")]
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Actor {
    Maintainer,
    Host,
    #[cfg(feature = "typescript")]
    Requester,
    #[cfg(feature = "typescript")]
    Authorizer,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Action {
    Continue,
    Repair,
    Restore,
    Reapprove,
    Review,
    Reconcile,
    ManualInquiry,
    #[cfg(feature = "typescript")]
    Observe,
    #[cfg(feature = "typescript")]
    Close,
    #[cfg(feature = "typescript")]
    Repropose,
    #[cfg(feature = "typescript")]
    Reselect,
    #[cfg(feature = "typescript")]
    Compare,
    #[cfg(feature = "typescript")]
    Refer,
    Stop,
    #[cfg(feature = "typescript")]
    Pause,
    #[cfg(feature = "typescript")]
    LimitScope,
}

impl Action {
    fn present(self, at: Option<u64>) -> Value {
        #[cfg(feature = "typescript")]
        use Actor::Requester;
        use Actor::{Host, Maintainer};
        let (actor, trigger, message) = match self {
            Self::Continue => (Host, "JOB_UPDATED", "実行状況を確認します。"),
            Self::Repair => (
                Host,
                "JOB_UPDATED",
                "承認済みの範囲と予算内で候補を修正します。",
            ),
            Self::Restore => (
                Maintainer,
                "RESTORED",
                "検査環境と実行基盤を復旧してください。",
            ),
            Self::Reapprove => (
                Maintainer,
                "NEW_VERSION",
                "旧案件の終了を確認し、新版を再承認してください。",
            ),
            Self::Review => (
                Maintainer,
                "REVIEWED",
                "記録を照合して次の対応を判断してください。",
            ),
            Self::Reconcile => (Host, "POLL", "発行済みの操作を再送せず、結果を照会します。"),
            Self::ManualInquiry => (
                Maintainer,
                "MANUAL_RESULT",
                "自動照会を終了しました。再送せずに結果を照会してください。",
            ),
            #[cfg(feature = "typescript")]
            Self::Observe => (
                Host,
                "REPORT_OR_DEADLINE",
                "マージ済みです。担当者の利用結果を待っています。",
            ),
            #[cfg(feature = "typescript")]
            Self::Close => (Host, "NONE", "利用結果から目的の達成を確認しました。"),
            #[cfg(feature = "typescript")]
            Self::Repropose => (
                Requester,
                "NEW_EVIDENCE",
                "未達の根拠と異なる改善仮説を添えて再提案してください。",
            ),
            #[cfg(feature = "typescript")]
            Self::Reselect => (Host, "SCAN", "達成を確認しました。次の候補を比較します。"),
            #[cfg(feature = "typescript")]
            Self::Compare => (
                Host,
                "NEW_EVIDENCE",
                "未達の根拠と異なる改善手段を含めて全候補を比較します。",
            ),
            #[cfg(feature = "typescript")]
            Self::Refer => (
                Host,
                "JOB_UPDATED",
                "異なる手段を選定しました。新しい案件で処理を確認します。",
            ),
            Self::Stop => (
                Maintainer,
                "REQUALIFIED",
                "自動処理を停止しました。影響範囲と再発防止策を確認してください。",
            ),
            #[cfg(feature = "typescript")]
            Self::Pause => (
                Maintainer,
                "REAUTHORIZED",
                "観測期限を過ぎました。自律着手を保留し、観測経路を点検してください。",
            ),
            #[cfg(feature = "typescript")]
            Self::LimitScope => (
                Maintainer,
                "REVIEWED",
                "観測期限を過ぎました。自律範囲の拡大を保留してください。",
            ),
        };
        let mut action = json!({"code":self,"actor":actor,"trigger":trigger,"message":message});
        if let Some(at) = at {
            action["nextAt"] = at.into();
        }
        action
    }
}

pub(crate) fn advice(job: &Value) -> Value {
    if !job["pending"].is_null() {
        let next = if job["polls"] == 0 {
            job["issuedAt"].as_u64()
        } else {
            job["nextPoll"].as_u64()
        };
        return if next.is_some() {
            Action::Reconcile.present(next)
        } else {
            Action::ManualInquiry.present(None)
        };
    }
    let action = match job["phase"].as_str() {
        Some("INCIDENT") => Action::Stop,
        Some("HELD") => match job["reason"].as_str() {
            Some("REVOKED" | "UNAPPROVED" | "QUALIFICATION" | "STALE" | "DEADLINE" | "EXPIRED") => {
                Action::Reapprove
            }
            Some("EXECUTION" | "NO_RESERVATION" | "MISSING_RECEIPT" | "OUTPUT" | "PLATFORM") => {
                Action::Restore
            }
            _ => Action::Review,
        },
        Some("BUILD") if number(&job["attempt"]) > 1 && !array(&job["failures"]).is_empty() => {
            Action::Repair
        }
        _ => Action::Continue,
    };
    action.present(job["ciWait"]["nextPoll"].as_u64())
}

#[cfg(feature = "typescript")]
fn description(code: &str, rule: &str, key: &str, action: &Value) -> Value {
    let fact = match code {
        "PENDING_OPERATION" => "発行済みの操作結果が未確定です。",
        "NOT_REPRODUCED" => "基点で対象の不具合を再現できませんでした。",
        "REGRESSION" => "基点で既存の検査が失敗しました。",
        "SCOPE" => "対象の実ファイルが承認済みのプロファイルに一致しません。",
        "BUDGET" => "試行回数または費用が上限に達しました。",
        "REPEATED" => "同じ候補で同じ検査が失敗しました。",
        "REVOKED" | "UNAPPROVED" | "QUALIFICATION" | "STALE" | "DEADLINE" | "EXPIRED" => {
            "実行に必要な承認条件を満たしていません。"
        }
        "WAIT" => "マージ後の利用結果はまだ確定していません。",
        "OBSERVED" => "利用結果が目標を満たしました。",
        "REEVALUATE" => "利用結果が目標に届きませんでした。",
        "REVIEW" => "期限内の報告に達成と未達が混在しています。",
        "SUSPENDED" => "検証の見逃しまたは観測の矛盾を検出しました。",
        "OVERDUE" | "NO_EXPANSION" => "期限内に有効な観測結果を確認できませんでした。",
        _ => "ジョブを停止しました。監査記録に停止理由があります。",
    };
    json!({"code":code,"rule":rule,"subject":key,"message":fact,"action":action["code"]})
}

#[cfg(feature = "typescript")]
fn tracking(auth: &Authority<'_>, job: &Value, key: &str) -> Result<Value> {
    let item = auth.gov().accepted(&job["order"])?;
    let track = &item["tracking"];
    ensure!(
        track["work"] == key && track["merge"] == job["merge"] && positive(&track["deadline"]),
        "R22"
    );
    Ok(item)
}

#[cfg(feature = "typescript")]
fn has_alternative(auth: &Authority<'_>, key: &str) -> Result<bool> {
    Ok(auth.ledger.db.query_row(
        "SELECT EXISTS(SELECT 1 FROM gov_proposals p JOIN gov_decisions d USING(k)
         WHERE json_extract(p.record,'$.proposal.parent.key')=?
           AND json_extract(d.record,'$.delegation') IS NOT NULL AND d.work IS NOT NULL)",
        [key],
        |r| r.get(0),
    )?)
}

#[cfg(feature = "typescript")]
fn after_merge(
    auth: &Authority<'_>,
    job: &Value,
    key: &str,
    now: u64,
    response: &mut Value,
) -> Result<()> {
    let item = tracking(auth, job, key)?;
    let track = &item["tracking"];
    let deadline = number(&track["deadline"]);
    let reports = array(&item["observations"]);
    let delegated = job["approvalSource"] == "delegation";
    let outcome = observed_outcome(reports);
    let result = if delegated {
        let follow = auth.ledger.last("follow", key)?;
        match follow["action"].as_str() {
            Some("SUSPENDED") => "SUSPENDED",
            _ if matches!(outcome, Some("REVIEW" | "SUSPENDED")) => "SUSPENDED",
            Some("OVERDUE") => "OVERDUE",
            Some("OBSERVED") if outcome == Some("OBSERVED") => "OBSERVED",
            Some("REEVALUATE") if outcome == Some("REEVALUATE") => "REEVALUATE",
            _ if now >= deadline || outcome == Some("NO_EXPANSION") => "OVERDUE",
            _ => "WAIT",
        }
    } else {
        outcome.unwrap_or(if now >= deadline {
            "NO_EXPANSION"
        } else {
            "WAIT"
        })
    };
    let (status, action) = match result {
        "SUSPENDED" => (Status::Blocked, Action::Stop),
        "REVIEW" => (Status::Blocked, Action::Review),
        "NO_EXPANSION" => (Status::Blocked, Action::LimitScope),
        "OVERDUE" => (Status::Blocked, Action::Pause),
        "OBSERVED" if delegated => (Status::Closed, Action::Reselect),
        "OBSERVED" => (Status::Closed, Action::Close),
        "REEVALUATE" if delegated && has_alternative(auth, key)? => (Status::Closed, Action::Refer),
        "REEVALUATE" if delegated => (Status::Closed, Action::Compare),
        "REEVALUATE" => (Status::Closed, Action::Repropose),
        _ => (Status::Wait, Action::Observe),
    };
    let next = action.present((result == "WAIT").then_some(deadline));
    response["stage"] = json!(Stage::Outcome);
    response["status"] = json!(status);
    response["outcome"] = result.into();
    response["observation"] = json!({"owner":track["owner"], "deadline":deadline});
    response["diagnostics"] = json!([description(
        result,
        if delegated { "R35" } else { "R22" },
        key,
        &next
    )]);
    response["nextAction"] = next;
    Ok(())
}

#[cfg(feature = "typescript")]
pub(crate) fn assess(auth: &Authority<'_>, job: &Value, now: u64) -> Result<Value> {
    let key = job["id"].as_str().context("STATE")?;
    let audit = auth
        .ledger
        .audit(job["auditRef"].as_str().context("AUDIT")?)?;
    ensure!(
        audit["id"] == key && audit["version"] == job["version"] && audit["phase"] == job["phase"],
        "AUDIT"
    );
    let delegated = job["approvalSource"] == "delegation";
    let mut response = json!({
        "stage":Stage::Job, "key":key, "orderDigest":job["orderDigest"],
        "source": if delegated { "delegation" } else { "individual" },
        "phase":job["phase"], "auditRef":job["auditRef"], "status":Status::Wait,
        "canRequestApproval":false, "canAdmit":false, "diagnostics":[], "unchecked":[]
    });
    if job["phase"] == "MERGED" {
        after_merge(auth, job, key, now, &mut response)?;
        return Ok(response);
    }
    let next = advice(job);
    if !job["pending"].is_null() {
        response["diagnostics"] = json!([description("PENDING_OPERATION", "R11", key, &next)]);
    } else if job["phase"] == "HELD" || job["phase"] == "INCIDENT" {
        let reason = job["reason"]
            .as_str()
            .filter(|s| {
                (2..=64).contains(&s.len())
                    && s.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
            })
            .unwrap_or("HELD");
        let rule = audit["evidence"]["rule"].as_str().unwrap_or("R40");
        response["status"] = json!(if job["phase"] == "INCIDENT" {
            Status::Blocked
        } else {
            Status::Closed
        });
        response["diagnostics"] = json!([description(reason, rule, key, &next)]);
    }
    response["nextAction"] = next;
    Ok(response)
}

#[cfg(feature = "typescript")]
impl Factory {
    pub(crate) fn supervise_outcome(&self, key: &str, now: u64) -> Result<Option<u64>> {
        self.ledger.atomic(|| {
            let job = self.ledger.load(key)?;
            if job["phase"] != "MERGED" || job["approvalSource"] == "delegation" {
                return Ok(None);
            }
            let auth = self.auth();
            let item = tracking(&auth, &job, key)?;
            let track = &item["tracking"];
            if observed_outcome(array(&item["observations"])).is_some() {
                return Ok(None);
            }
            ensure!(time(now), "CLOCK");
            let deadline = number(&track["deadline"]);
            if now < deadline {
                return Ok(Some(deadline));
            }
            auth.gov().expire(&item["proposal"], now)?;
            Ok(None)
        })
    }
}
