use serde::{Deserialize, Serialize};

pub const LINE: usize = 1024;
pub const LIMIT: usize = 16 * 1024 * 1024;

pub fn valid_id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

macro_rules! codes {
    ($name:ident { $($variant:ident => $wire:literal $(, $label:literal)?);+ $(;)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename=$wire)] $variant),+
        }
        impl $name {
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => codes!(@label $wire $(,$label)?)),+ }
            }
        }
    };
    (@label $wire:literal,$label:literal) => {$label};
    (@label $wire:literal) => {$wire};
}
codes!(Mode {
    SelfCheck=>"self","自己計測"; Profile=>"profile","プロファイル実行"; Worker=>"worker","ワーカー"; Plan=>"plan","計画検証";
    Qualification=>"qualification","模擬実行"; Local=>"local","ローカル模擬"; Maintenance=>"maintenance","保守検証"; Discovery=>"discovery","課題発見"
});
codes!(Stage {
    Prepare=>"PREPARE","準備"; Simulation=>"SIMULATION","ローカル模擬"; Checkout=>"CHECKOUT","基点確認"; Measure=>"MEASURE","計測";
    Select=>"SELECT","選定"; Admit=>"ADMIT","承認確認"; Build=>"BUILD","候補作成";
    Verify=>"VERIFY","検証"; Publish=>"PUBLISH","公開準備"; Ci=>"CI","CI 照会";
    Merge=>"MERGE","マージ照合"; Confirm=>"CONFIRM","反映確認"; Observe=>"OBSERVE","利用結果の観測";
    Audit=>"AUDIT","履歴照合"; Monitor=>"MONITOR","変更監視"; Test=>"TEST","テスト"; Apply=>"APPLY","差分適用";
    Wait=>"WAIT","次回巡回待ち"
});
codes!(Program {Docker=>"docker";Git=>"git";Node=>"node";Cargo=>"cargo";Curl=>"curl";Target=>"target";Gh=>"gh";Codex=>"codex"});
codes!(Role {
    Cleanup=>"CLEANUP","後処理";Network=>"NETWORK","外部通信";Model=>"MODEL","修正依頼";Execute=>"EXECUTE","実行";
    Read=>"GIT_READ","Git 読取"; Write=>"GIT_WRITE","Git 記録"; Clone=>"CLONE","複製"; Checkout=>"CHECKOUT","基点展開";
    Control=>"CONTROL","対照確認"; Candidate=>"CANDIDATE","候補検証"; Verify=>"VERIFY","検証計測"; Observe=>"OBSERVE","利用結果計測";
    Arguments=>"ARGUMENTS","引数検査";Input=>"INPUT","入力検査"; Fetch=>"FETCH","情報取得";
    Test=>"TEST","テスト"; Apply=>"APPLY","差分適用"; Ci=>"CI","CI 照会"; Confirm=>"CONFIRM","反映確認"
});
codes!(Fault {Timeout=>"TIMEOUT","時間超過"; Output=>"OUTPUT","出力量超過"; Io=>"IO","入出力異常"; StopUnknown=>"STOP_UNKNOWN","停止未確認"});
codes!(WaitFor {Ci=>"CI","CI 待ち"; Confirm=>"CONFIRM","反映確認待ち"});
codes!(Mark {
    Verified=>"VERIFIED","検証済み"; Sending=>"SENDING","送信準備"; Sent=>"SENT","送信記録済み";
    Ref=>"REF_CONFIRMED","参照作成確認"; Pr=>"PR_CONFIRMED","PR 作成確認"; Ci=>"CI_PASSED","CI 合格確認";
    Status=>"STATUS_CONFIRMED","検証状態確認"; MergeReply=>"MERGE_RESPONSE","マージ応答"; Merged=>"MERGED","反映確認済み";
    Unknown=>"UNKNOWN","反映未確認"; Held=>"HELD","保留"; Incident=>"INCIDENT","異常"; Applied=>"APPLIED","差分適用済み";
    Stopped=>"STOPPED","監視停止"; Failed=>"FAILED","検査失敗"; Retry=>"RETRY","修正再試行"
});
codes!(Choice {Select=>"SELECT";Idle=>"IDLE";Held=>"HELD"});
codes!(Pending {CreateRef=>"createRef";CreatePr=>"createPR";PublishStatus=>"publishStatus";Merge=>"merge"});
codes!(Phase {
    Queued=>"QUEUED";Admitted=>"ADMITTED";Build=>"BUILD";Verify=>"VERIFY";Publishing=>"PUBLISHING";
    Published=>"PUBLISHED";Issued=>"ISSUED";Unknown=>"UNKNOWN";Incident=>"INCIDENT";Held=>"HELD";Merged=>"MERGED"
});
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CycleResult {
    Job(Phase),
    Other(Decision),
}
codes!(Decision {
    Proposed=>"PROPOSED";ReviewReady=>"REVIEW_READY";Written=>"WRITTEN";
    Select=>"SELECT"; Wait=>"WAIT"; Reconcile=>"RECONCILE";Idle=>"IDLE" });
impl CycleResult {
    pub fn label(self) -> &'static str {
        match self {
            Self::Job(p) => p.label(),
            Self::Other(d) => d.label(),
        }
    }
}
codes!(Outcome { Unverified=>"UNVERIFIED"; Observed=>"OBSERVED";Reevaluate=>"REEVALUATE";Suspended=>"SUSPENDED";Overdue=>"OVERDUE" });
codes!(End {Success=>"SUCCESS";Failure=>"FAILURE";Pending=>"PENDING";Unknown=>"UNKNOWN";Error=>"ERROR"});
codes!(Gap {Queue=>"QUEUE_FULL"; Size=>"SIZE_LIMIT"});
codes!(Reason {
    Moved=>"MERGE_MOVED";PrChanged=>"PR_CHANGED";Sha=>"SHA";Controls=>"CONTROLS";Execution=>"EXECUTION";
    Subprocess=>"SUBPROCESS";Git=>"GIT";Github=>"GITHUB";Poll=>"POLL";Scope=>"SCOPE";
    Base=>"BASE_MISMATCH";Checkout=>"CHECKOUT";Timeout=>"TIMEOUT";Limit=>"LIMIT";Expired=>"EXPIRED";Slot=>"SLOT_EXPIRED";
    Revoked=>"REVOKED";Budget=>"BUDGET";CiFailed=>"CI_FAILED";CiTimeout=>"CI_TIMEOUT";CiHead=>"CI_HEAD_CHANGED";
    Conflict=>"REMOTE_CONFLICT";Denied=>"DENIED";Observation=>"OBSERVATION_FAILED";Overdue=>"OBSERVATION_OVERDUE";
    Missing=>"PENDING_RESULT";Changed=>"QUALIFICATION_CHANGED";QualificationFailed=>"QUALIFICATION_FAILED";ConfirmedMiss=>"CONFIRMED_MISS";
    Candidate=>"CANDIDATE_MISMATCH";Evidence=>"EVIDENCE_MISMATCH";
    Repeated=>"REPEATED";Outside=>"OUTSIDE_CHANGE";Blocked=>"BLOCKED";Output=>"OUTPUT_LIMIT";Invalid=>"INVALID_ANSWER";
    Runtime=>"RUNTIME_ERROR";Control=>"CONTROL";Test=>"TEST_FAILED";Patch=>"PATCH_MISMATCH";Stop=>"STOP_REQUESTED";
    NoAnswer=>"NO_ANSWER";ChangedTree=>"CANDIDATE_CHANGED";Stale=>"STALE_SOURCE";Mismatch=>"SELECTION_DIGEST"
});

#[derive(Serialize, Deserialize, Debug)]
pub struct Row {
    pub v: u8,
    pub run: String,
    pub seq: u64,
    pub ms: u64,
    #[serde(flatten)]
    pub event: Event,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Event {
    Start {
        at_ms: u64,
        pid: u32,
        mode: Mode,
        apply: bool,
    },
    Step {
        id: u64,
        stage: Stage,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        cycle: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        profile: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        attempt: Option<u64>,
    },
    Child {
        id: u64,
        step: u64,
        program: Program,
        role: Role,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        workload: Option<u64>,
        limit_ms: u64,
        pid: u32,
    },
    SpawnError {
        id: u64,
        step: u64,
        program: Program,
        role: Role,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        workload: Option<u64>,
        limit_ms: u64,
    },
    Exit {
        id: u64,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        code: Option<u32>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        signal: Option<u32>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        error: Option<Fault>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        duration_ms: Option<u64>,
    },
    Wait {
        #[serde(rename = "for")]
        target: WaitFor,
        next_ms: u64,
        deadline_ms: u64,
    },
    Mark {
        state: Mark,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        pr: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        reason: Option<Reason>,
    },
    Measurement {
        choice: Choice,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        arguments: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        input: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        controls: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        candidates: Option<u64>,
    },
    Job {
        cycle: u64,
        profile: u64,
        attempt: u64,
        phase: Phase,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        pending: Option<Pending>,
    },
    Cycle {
        cycle: u64,
        result: CycleResult,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        profile: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        attempt: Option<u64>,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        reason: Option<Reason>,
    },
    Outcome {
        cycle: u64,
        result: Outcome,
    },
    Beat {},
    End {
        result: End,
        #[serde(
            skip_serializing_if = "Option::is_none",
            default,
            deserialize_with = "present"
        )]
        reason: Option<Reason>,
    },
    Gap {
        reason: Gap,
    },
}

fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
