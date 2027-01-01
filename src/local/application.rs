use super::ledger::{Job, Phase};
use crate::{
    assessment::observation::Outcome,
    quint::{Machine, V, application::State},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;

fn select(s: &State, action: &str, matches: impl Fn(&State) -> bool) -> Result<State> {
    let mut choices = s
        .transitions()
        .into_iter()
        .filter(|t| t.actions.first().is_some_and(|(name, _)| *name == action))
        .map(|t| t.state)
        .filter(matches);
    let next = choices
        .next()
        .with_context(|| format!("APPLICATION_{action}: disabled"))?;
    ensure!(
        choices.all(|other| other == next),
        "APPLICATION_{action}: ambiguous"
    );
    Ok(next)
}

fn only(s: &State, action: &str) -> Result<State> {
    select(s, action, |_| true)
}

fn write(s: &State, stage: &str) -> Result<State> {
    select(s, "Recheck", |next| {
        next.live.truth() && next.stage == V::from(stage)
    })
}

fn uncertain(s: &State) -> Result<State> {
    if s.stage == V::from("UNKNOWN") {
        return only(s, "Read");
    }
    only(s, "Uncertain")
}

fn resolve(s: &State, result: &str) -> Result<State> {
    let resolved = select(s, "Resolve", |next| next.remote == V::from(result))?;
    if result == "APPLIED" {
        only(&resolved, "Record")
    } else {
        only(&resolved, "Stop")
    }
}

fn phase(s: &State) -> Result<Phase> {
    if s.stage == V::from("INCIDENT") {
        return Ok(Phase::Incident);
    }
    match s.phase.json().as_str() {
        Some("EMPTY") => Ok(Phase::Queued),
        Some("READY") => Ok(Phase::Admitted),
        Some("CHECKING") if s.candidate.json()["head"] == 0 => Ok(Phase::Build),
        Some("CHECKING") => Ok(Phase::Verify),
        Some("HELD") => Ok(Phase::Held),
        Some("HANDED_OFF") => match s.stage.json().as_str() {
            Some("UNKNOWN") => Ok(Phase::Unknown),
            Some("HELD") => Ok(Phase::Held),
            Some("CLAIMED" | "FLIGHT")
                if s.issued.json().as_array().is_some_and(|ops| ops.len() == 4) =>
            {
                Ok(Phase::Issued)
            }
            Some("IDLE" | "PREPARED")
                if s.confirmed
                    .json()
                    .as_array()
                    .is_some_and(|ops| ops.len() == 3) =>
            {
                Ok(Phase::Published)
            }
            Some("IDLE" | "PREPARED" | "CLAIMED" | "FLIGHT") => Ok(Phase::Publishing),
            _ => bail!("APPLICATION_STAGE"),
        },
        Some("MERGED" | "OBSERVED" | "UNMET" | "INCONCLUSIVE" | "REVIEW") => Ok(Phase::Merged),
        _ => bail!("APPLICATION_PHASE"),
    }
}

impl Job {
    fn content_symbol(&self) -> Result<V> {
        let current = self
            .trials
            .last()
            .and_then(|t| t.answer.as_ref())
            .context("MISSING_ANSWER")?;
        let first = self
            .trials
            .first()
            .and_then(|t| t.answer.as_ref())
            .context("MISSING_ANSWER")?;
        // Replies には2種類しかない。再発の判定には実際のツリーと検査 ID を使う。
        Ok(V::from(if current["changes"] == first["changes"] {
            1
        } else {
            2
        }))
    }

    pub(super) fn guard_freeze(&self) -> Result<State> {
        let s = &self.application;
        let candidate = s.frozen();
        select(s, "Freeze", |next| next.candidate == candidate)
    }

    pub(super) fn guard_transmit(&self) -> Result<State> {
        write(&self.application, "FLIGHT")
    }

    fn readback(&self, result: &str) -> Result<State> {
        let s = &self.application;
        if s.remote == V::from("PENDING") {
            return resolve(s, result);
        }
        // CLAIM と SENT の間の中断では、同じ要求の確定結果を得るまで送信を仮定できない。
        if let Some(claim) = &self.interrupted_claim {
            let flight = write(claim, "FLIGHT")?;
            return resolve(&uncertain(&flight)?, result);
        }
        resolve(&self.guard_transmit()?, result)
    }

    pub(super) fn prepare_write(&mut self) -> Result<()> {
        self.application = write(&self.application, "PREPARED")?;
        Ok(())
    }

    pub(super) fn repair(&self) -> Result<State> {
        let s = &self.application;
        let next = only(s, "Violation")?;
        ensure!(phase(&next)? == Phase::Admitted, "BUDGET");
        Ok(next)
    }

    fn rejected(&self) -> Result<State> {
        let s = &self.application;
        let reason = self.stopped.as_deref().context("MISSING_STOP_REASON")?;
        match s.phase.json().as_str() {
            Some("EMPTY") => select(s, "Admit", |next| !next.mandate.field("current").truth()),
            Some("READY") => only(s, "RejectBase"),
            Some("CHECKING") => match reason {
                "REPEATED" => only(s, "Violation"),
                "INPUT_MISMATCH" if self.trials.last().is_some_and(|trial| !trial.launched) => {
                    select(s, "Launch", |next| next.buffer == V::from(0))
                }
                "UNRESOLVED" | "CRITERIA" | "SCOPE"
                    if self
                        .trials
                        .last()
                        .is_some_and(|trial| trial.launched && trial.answer.is_none()) =>
                {
                    let field = match reason {
                        "UNRESOLVED" => "resolved",
                        "CRITERIA" => "criteria",
                        _ => "files",
                    };
                    select(s, "Receive", |next| !next.answer.field(field).truth())
                }
                _ => only(s, "Expire"),
            },
            Some("HANDED_OFF") => {
                let (field, invalid) = match reason {
                    "STALE" => ("inputs", V::from(6_i64)),
                    "QUALIFICATION" | "QUALIFICATION_CHANGED" => ("healthy", V::from(false)),
                    "BASE_MISMATCH" | "GITHUB_BASE_CHANGED" => ("base", V::from(11_i64)),
                    "CANDIDATE_MISMATCH" | "CI_HEAD_CHANGED" | "IMMUTABLE_REF" => {
                        ("head", V::from(99_i64))
                    }
                    "EVIDENCE_MISMATCH" | "RECEIPT" | "MISSING_EVIDENCE" => {
                        ("receipt", V::from(0_i64))
                    }
                    "BUDGET" => ("budget", V::from(false)),
                    _ => ("authorized", V::from(false)),
                };
                let revoked = select(s, "Recheck", |next| {
                    !next.live.truth() && next.snapshot.field(field) == invalid
                })?;
                if self.pending().is_some() {
                    uncertain(&revoked)
                } else {
                    only(&revoked, "Fenced")
                }
            }
            _ => bail!("APPLICATION_REJECTION"),
        }
    }

    fn observe(&self, at: u64) -> Result<State> {
        let s = &self.application;
        let outcome = self.outcome(at).context("MISSING_OBSERVATION")?;
        let symbol = match outcome {
            Outcome::Observed => "OBSERVED",
            Outcome::Reevaluate => "UNMET",
            Outcome::NoExpansion | Outcome::Overdue => "INCONCLUSIVE",
            Outcome::Review => "REVIEW",
            Outcome::Suspended
                if s.phase == V::from("MERGED") || s.phase == V::from("INCONCLUSIVE") =>
            {
                "UNMET"
            }
            Outcome::Suspended if s.live.truth() => return only(s, "Revoke"),
            Outcome::Suspended | Outcome::Wait => return only(s, "Read"),
        };
        if s.phase == V::from(symbol) {
            return only(s, "Read");
        }
        let observed = select(s, "Observe", |next| next.phase == V::from(symbol))?;
        if outcome == Outcome::Suspended && observed.live.truth() {
            return only(&observed, "Revoke");
        }
        Ok(observed)
    }

    fn successor(&self, event: &str, at: u64) -> Result<State> {
        let s = &self.application;
        match event {
            "QUEUE" => match State::initial().as_slice() {
                [initial] => Ok(initial.clone()),
                _ => bail!("APPLICATION_init"),
            },
            "ADMIT" => select(s, "Admit", |next| next.phase == V::from("READY")),
            "RESERVE" if s.phase == V::from("CHECKING") => {
                let previous = self.trials.iter().rev().nth(1).context("MISSING_TRIAL")?;
                ensure!(
                    previous.launched && previous.answer.is_some() && !previous.failures.is_empty(),
                    "UNFINISHED_TRIAL"
                );
                only(&self.repair()?, "Reserve")
            }
            "RESERVE" => only(s, "Reserve"),
            "LAUNCH" => select(s, "Launch", |next| next.buffer == s.attempt),
            "ANSWER" => {
                let answer =
                    s.codex_answer(V::from(self.trials.len() as i64), self.content_symbol()?);
                select(s, "Receive", |next| next.answer == answer)
            }
            "FREEZE" => self.guard_freeze(),
            "HANDOFF" => select(s, "Verify", |next| next.phase == V::from("HANDED_OFF")),
            "CLAIM" if s.stage == V::from("IDLE") => write(&write(s, "PREPARED")?, "CLAIMED"),
            "CLAIM" => write(s, "CLAIMED"),
            "SENT" => self.guard_transmit(),
            "CONFIRM" => self.readback("APPLIED"),
            "DENIED" => self.readback("DENIED"),
            "INCIDENT" if s.remote == V::from("PENDING") => resolve(s, "CONFLICT"),
            "INCIDENT" => only(s, "DetectConflict"),
            "HELD" => self.rejected(),
            "UNRESOLVED" if self.stopped.is_some() && s.stage == V::from("CLAIMED") => {
                self.rejected()
            }
            "UNRESOLVED" | "MISSING_EVIDENCE" | "LOST_REPLY" => uncertain(s),
            "TAKEOVER" if self.pending().is_some() => uncertain(s),
            "OBSERVE" => self.observe(at),
            "TAKEOVER" | "POLL_SLOT" | "WAIT_CI" | "CI_PASSED" => only(s, "Read"),
            _ => bail!("UNKNOWN_AUDIT_EVENT {event}"),
        }
    }

    pub(super) fn advance(&mut self, event: &str, at: u64) -> Result<()> {
        let next = self.successor(event, at)?;
        let issued = self
            .operations
            .iter()
            .map(|op| &op.kind)
            .collect::<Vec<_>>();
        let confirmed = self
            .operations
            .iter()
            .filter(|op| op.confirmed)
            .map(|op| &op.kind)
            .collect::<Vec<_>>();
        let launches = self
            .trials
            .iter()
            .enumerate()
            .filter_map(|(i, t)| t.launched.then_some(i + 1))
            .collect::<Vec<_>>();
        ensure!(
            next.attempt == V::from(self.trials.len() as i64)
                && next.launches.json() == json!(launches)
                && next.handoffs == V::from(i64::from(self.receipt.is_some()))
                && (next.candidate.json()["head"] != 0)
                    == self.trials.last().is_some_and(|t| t.candidate.is_some())
                && next.issued.json() == json!(issued)
                && next.confirmed.json() == json!(confirmed)
                && next.merge.json()["verified"] == self.merge.is_some(),
            "APPLICATION_HISTORY {event}"
        );
        let projected = phase(&next)?;
        self.phase = match event {
            "HELD" if projected == Phase::Queued => Phase::Held,
            _ => projected,
        };
        let previous = std::mem::replace(&mut self.application, next);
        if projected != Phase::Unknown {
            self.interrupted_claim = None;
        } else if previous.stage == V::from("CLAIMED") && self.application.live.truth() {
            self.interrupted_claim = Some(previous);
        }
        Ok(())
    }
}
