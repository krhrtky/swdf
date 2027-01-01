use super::{Eligibility, Exclusion, FetchedIssue, IssueRef, IssueSnapshot, Settings};
use crate::local::checks::api::Api;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize)]
pub(super) struct CheckedIssue {
    #[serde(flatten)]
    snapshot: IssueSnapshot,
    readiness: Readiness,
}

#[derive(Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Decision {
    #[default]
    Ready,
    Blocked,
    Escalate,
}

#[derive(Serialize, Deserialize, Default)]
struct Readiness {
    decision: Decision,
    reasons: BTreeSet<String>,
    missing: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct IssueWait {
    checked_at: u64,
    next_check_at: u64,
    delay_seconds: u64,
}

pub(super) struct WaitingIssue<'a> {
    pub issue: CheckedIssue,
    pub wait: IssueWait,
    pub exclusion: Exclusion,
    pub source_check: Option<&'a str>,
}

impl IssueWait {
    pub fn next(
        settings: &Settings,
        previous: &Value,
        id: &str,
        current: &CheckedIssue,
        at: u64,
    ) -> Self {
        let old = &previous["issues"][id];
        let unchanged = old["bodyDigest"] == current.snapshot.body_digest
            && old["state"] == current.snapshot.state
            && old["assignees"] == current.snapshot.assignees
            && old["blockedBy"] == current.snapshot.blocked_by;
        let delay_seconds = if unchanged {
            previous["issueWaits"][id]["delaySeconds"]
                .as_u64()
                .map(|old| old.saturating_mul(2).min(settings.issue_retry_max_seconds))
                .unwrap_or(settings.issue_retry_seconds)
        } else {
            settings.issue_retry_seconds
        };
        Self {
            checked_at: at,
            next_check_at: at + delay_seconds,
            delay_seconds,
        }
    }
}

impl<'a> WaitingIssue<'a> {
    pub fn restore(
        proof: &'a Value,
        id: &str,
        reference: &IssueRef,
        repo_id: Option<&str>,
        base: &str,
        at: u64,
    ) -> Result<Option<Self>> {
        let value = &proof["issueWaits"][id];
        if value.is_null() {
            return Ok(None);
        }
        let wait: IssueWait = serde_json::from_value(value.clone())?;
        if at >= wait.next_check_at {
            return Ok(None);
        }
        let issue = CheckedIssue::restore(&proof["issues"][id], reference, repo_id)?;
        let (exclusion, source_check) = match issue.exclusion() {
            Some(reason) => (reason, None),
            None if proof["base"] != base => return Ok(None),
            None => {
                let reason = proof["sourceChecks"][id]
                    .as_str()
                    .filter(|s| matches!(*s, "SOURCE_MISSING" | "SOURCE_MISMATCH"))
                    .context("INVALID_ISSUE_WAIT")?;
                (Exclusion::Rule(Eligibility::Defer), Some(reason))
            }
        };
        Ok(Some(Self {
            issue,
            wait,
            exclusion,
            source_check,
        }))
    }
}

impl CheckedIssue {
    pub fn restore(value: &Value, reference: &IssueRef, repo_id: Option<&str>) -> Result<Self> {
        let checked: Self = serde_json::from_value(value.clone())?;
        let issue = &checked.snapshot;
        ensure!(
            issue.number == reference.number
                && issue.repository.eq_ignore_ascii_case(&reference.repository)
                && Some(issue.repository_id.as_str()) == repo_id,
            "GITHUB_ISSUE_CONFLICT"
        );
        Ok(checked)
    }

    pub fn assess(fetched: FetchedIssue, api: &Api) -> Self {
        let FetchedIssue { snapshot, body } = fetched;
        let mut readiness = Readiness::default();
        if snapshot.state == "CLOSED" {
            readiness.block("ISSUE_CLOSED");
        } else if snapshot.assignees > 0 {
            readiness.block("ISSUE_ASSIGNED");
        } else {
            readiness.check_body(&body, api);
            if snapshot.blocked_by > 0 {
                readiness.block("OPEN_DEPENDENCIES");
            }
        }
        Self {
            snapshot,
            readiness,
        }
    }

    pub fn exclusion(&self) -> Option<Exclusion> {
        match self.readiness.decision {
            Decision::Ready => None,
            Decision::Escalate => Some(Exclusion::IssueEscalated),
            Decision::Blocked if self.snapshot.state == "CLOSED" => {
                Some(Exclusion::Rule(Eligibility::Resolved))
            }
            Decision::Blocked if self.snapshot.assignees > 0 => {
                Some(Exclusion::Rule(Eligibility::AlreadyAssigned))
            }
            Decision::Blocked => Some(Exclusion::IssueBlocked),
        }
    }

    pub fn verify_selection(&self, previous: &Value) -> Result<()> {
        match self.exclusion() {
            Some(Exclusion::Rule(Eligibility::Resolved)) => bail!("ISSUE_CLOSED"),
            Some(Exclusion::Rule(Eligibility::AlreadyAssigned)) => bail!("ISSUE_ASSIGNED"),
            Some(Exclusion::IssueBlocked) => bail!("ISSUE_BLOCKED"),
            Some(Exclusion::IssueEscalated) => bail!("ISSUE_ESCALATED"),
            _ => ensure!(*previous == json!(self), "ISSUE_CHANGED"),
        }
        Ok(())
    }

    pub fn verify_history(&self, previous: &Value) -> Result<()> {
        if previous.is_null() {
            return Ok(());
        }
        let earlier: Self = serde_json::from_value(previous.clone())?;
        let current = &self.snapshot;
        // 先行 Issue が解決しても、この Issue の更新時刻は変わらないことがある。
        let prior = IssueSnapshot {
            blocked_by: current.blocked_by,
            ..earlier.snapshot
        };
        ensure!(
            prior.repository_id == current.repository_id
                && prior.node_id == current.node_id
                && (prior.updated_at < current.updated_at || prior == *current),
            "GITHUB_ISSUE_CONFLICT"
        );
        Ok(())
    }
}

fn args(text: &str) -> Option<(usize, usize)> {
    let (p, n) = text.strip_prefix('(')?.strip_suffix(')')?.split_once(',')?;
    let number = |s: &str| {
        let s = s.trim();
        if !s.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        s.parse::<usize>().ok()
    };
    let pair = (number(p)?, number(n)?);
    (1 <= pair.0 && pair.0 <= pair.1 && pair.1 <= 21).then_some(pair)
}

type Example = ((usize, usize), bool);

fn example(line: &str) -> Option<Example> {
    let (input, output) = line.strip_prefix("- ")?.split_once("->")?;
    Some((args(input.trim())?, output.trim().parse().ok()?))
}

fn placeholder(text: &str) -> bool {
    matches!(
        text.trim_matches(|c: char| !c.is_alphanumeric())
            .to_ascii_lowercase()
            .as_str(),
        "" | "todo" | "tbd" | "未定" | "未記入" | "なし"
    )
}

impl Readiness {
    fn block(&mut self, reason: &str) {
        if self.decision == Decision::Ready {
            self.decision = Decision::Blocked;
        }
        self.reasons.insert(reason.into());
    }

    fn escalate(&mut self, reason: &str) {
        self.decision = Decision::Escalate;
        self.reasons.insert(reason.into());
    }

    fn require(&mut self, field: &str) {
        self.block("INCOMPLETE");
        self.missing.insert(field.into());
    }

    fn sections<'a>(&mut self, body: &'a str) -> BTreeMap<&'a str, Vec<&'a str>> {
        let mut sections = BTreeMap::<&str, Vec<&str>>::new();
        let mut heading = "";
        for raw in body.lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if raw.starts_with("    ") || raw.trim_start_matches(' ').starts_with('\t') {
                self.block("INVALID_FORMAT");
            }
            if let Some(name) = line.strip_prefix("## ") {
                heading = name.trim();
                if !matches!(
                    heading,
                    "目的"
                        | "対象"
                        | "再現手順"
                        | "受入条件"
                        | "依存関係"
                        | "必要な権限"
                        | "未決事項"
                ) {
                    self.block("INVALID_FORMAT");
                }
                if sections.insert(heading, Vec::new()).is_some() {
                    self.escalate("DUPLICATE_SECTION");
                }
            } else if heading.is_empty()
                || line
                    .split_whitespace()
                    .next()
                    .is_some_and(|word| word.bytes().all(|b| b == b'#'))
                || line.starts_with("```")
                || line.starts_with("~~~")
                || line.contains("<!--")
            {
                self.block("INVALID_FORMAT");
            } else {
                sections.entry(heading).or_default().push(line);
            }
        }
        sections
    }

    fn check_body(&mut self, body: &str, api: &Api) {
        let sections = self.sections(body);
        let lines = |key: &str| sections.get(key).map(Vec::as_slice).unwrap_or_default();
        for (key, field) in [
            ("目的", "goal"),
            ("対象", "target"),
            ("再現手順", "reproduction"),
            ("受入条件", "acceptance"),
        ] {
            if lines(key).iter().all(|line| placeholder(line)) {
                self.require(field);
            }
        }
        for (key, field, reason) in [
            ("依存関係", "dependencies", "DECLARED_DEPENDENCY"),
            ("必要な権限", "permissions", "ADDITIONAL_PERMISSION"),
            ("未決事項", "decisions", "UNRESOLVED_DECISION"),
        ] {
            match sections.get(key).map(Vec::as_slice) {
                None | Some(["なし"]) => {}
                Some([]) => self.require(field),
                Some(_) if key == "依存関係" => self.block(reason),
                Some(_) => self.escalate(reason),
            }
        }
        if !self.missing.contains("target")
            && lines("対象") != [format!("{}#{}", api.file, api.method)]
        {
            self.escalate("TARGET_MISMATCH");
        }
        let cases = self.check_examples(lines("受入条件"), api);
        if !self.missing.contains("reproduction") {
            match lines("再現手順") {
                [call] => self.check_reproduction(call, api, &cases),
                _ => self.block("INVALID_REPRODUCTION"),
            }
        }
    }

    fn check_examples(&mut self, lines: &[&str], api: &Api) -> BTreeSet<Example> {
        let mut cases = BTreeSet::new();
        for line in lines {
            let Some(((p, n), expected)) = example(line) else {
                self.block("INVALID_EXAMPLE");
                continue;
            };
            cases.insert(((p, n), expected));
            if cases.contains(&((p, n), !expected)) {
                self.escalate("CONFLICTING_EXAMPLES");
            }
            if api.expected(p, n) != expected {
                self.escalate("EXPECTATION_MISMATCH");
            }
        }
        if !self.missing.contains("acceptance") {
            for (value, field) in [(true, "trueExample"), (false, "falseExample")] {
                if !cases.iter().any(|(_, output)| *output == value) {
                    self.require(field);
                }
            }
        }
        cases
    }

    fn check_reproduction(&mut self, call: &str, api: &Api, cases: &BTreeSet<Example>) {
        let Some((method, _)) = call.split_once('(') else {
            return self.block("INVALID_REPRODUCTION");
        };
        if method != api.method {
            return self.escalate("TARGET_MISMATCH");
        }
        let Some((p, n)) = args(&call[method.len()..]) else {
            return self.block("INVALID_REPRODUCTION");
        };
        if !api.ac1(p, n) {
            self.block("NOT_REPRODUCIBLE");
        }
        if !cases.iter().any(|(input, _)| *input == (p, n)) {
            self.require("reproductionExample");
        }
    }
}
