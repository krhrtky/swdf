use super::{
    Factory,
    git::Commit,
    ledger::{Job, Operation, Phase},
};
use crate::{
    assessment::observation,
    contract::{gate, hash},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

const OPS: [&str; 4] = ["createRef", "createPR", "publishStatus", "merge"];
const POLLS: [u64; 4] = [0, 5, 30, 120];

pub(super) struct Claimed<'a>(&'a mut Job);

impl Factory {
    fn request(&self, job: &Job, i: usize) -> Result<Value> {
        let c = job.candidate()?;
        let plan = self.profile.plan();
        let receipt = &job.receipt.as_ref().context("RECEIPT")?["data"]["receiptDigest"];
        let reference = format!("refs/heads/swdf/{}", self.profile.key());
        let body = match i {
            0 => json!({"ref":reference,"sha":c.head}),
            1 => {
                json!({"head":reference,"base":"main","workId":self.profile.request["order"]["workId"],"digest":plan["orderDigest"],"receipt":receipt})
            }
            2 => {
                json!({"sha":c.head,"context":"swdf/verified-v1","state":"success","receipt":receipt})
            }
            3 => json!({"number":self.profile.pr(),"sha":c.head,"merge_method":"merge"}),
            _ => anyhow::bail!("INVALID_OPERATION"),
        };
        Ok(
            json!({"repo":self.profile.request["order"]["repo"],"operation":OPS[i],"actor":(["publisher","publisher","verifier","merger"][i]),"body":body}),
        )
    }

    fn applied(&self, job: &Job, i: usize) -> Result<Value> {
        let mut value = self.request(job, i)?;
        match i {
            1 => {
                value["pr"] = json!(self.profile.pr());
                value["head"] = json!(job.candidate()?.head);
            }
            2 => value["app"] = self.profile.plan()["app"].clone(),
            3 => {
                let merged = self.product.merge(&self.profile.base, job.candidate()?)?;
                value["merge"] = json!(merged);
                value["target"] = json!("main");
                value["merged"] = json!(true);
                value["tip"] = json!(merged.head);
            }
            _ => {}
        }
        Ok(value)
    }

    fn matches(&self, job: &Job, i: usize, value: &Value) -> Result<bool> {
        if i != 3 {
            return Ok(value == &self.applied(job, i)?);
        }
        let mut expected = self.request(job, i)?;
        let Ok(merged) = serde_json::from_value::<Commit>(value["merge"].clone()) else {
            return Ok(false);
        };
        let h = job.candidate()?;
        expected["merge"] = json!(merged);
        expected["merged"] = json!(true);
        expected["target"] = json!("main");
        expected["tip"] = json!(merged.head);
        Ok(value == &expected
            && merged.parents == [self.profile.base.as_str(), h.head.as_str()]
            && merged.tree == h.tree
            && self.product.read(&merged.head)? == merged
            && self.product.contains(&merged.head)?)
    }

    pub(super) fn verify_confirmations(&self, job: &Job) -> Result<()> {
        ensure!(job.operations.len() <= OPS.len(), "OPERATION_COUNT");
        for (index, op) in job.operations.iter().enumerate() {
            ensure!(
                op.kind == OPS[index] && op.body == hash(&self.request(job, index)?),
                "REMOTE_CONFLICT"
            );
            if !op.confirmed {
                ensure!(index + 1 == job.operations.len(), "PENDING_PREDECESSOR");
                continue;
            }
            let value = self.ledger.query(op)?.context("STALE_PUBLICATION")?;
            ensure!(self.matches(job, index, &value)?, "REMOTE_CONFLICT");
            if index == 3 {
                ensure!(
                    job.phase == Phase::Merged && value["merge"] == json!(job.merge),
                    "MERGE_EVIDENCE"
                );
            }
        }
        ensure!(
            job.phase != Phase::Merged || (job.operations.len() == 4 && job.pending().is_none()),
            "MISSING_CONFIRMATION"
        );
        Ok(())
    }

    fn recheck_write(&mut self, job: &Job, i: usize) -> Result<(Value, super::profile::Live)> {
        ensure!(
            i < OPS.len() && job.operations[..i].iter().all(|op| op.confirmed),
            "PREDECESSOR"
        );
        if i >= 2 && self.profile.permit.is_some() {
            let head = &job.candidate()?.head;
            ensure!(
                job.ci
                    .as_ref()
                    .is_some_and(|ci| ci.passed && &ci.head == head),
                "CI_PENDING"
            );
        }
        let proof = self.proof(job)?;
        self.verify_confirmations(job)?;
        let request = self.request(job, i)?;
        ensure!(
            job.application.phase.json() == "HANDED_OFF"
                && request["operation"] == job.application.ops().json()[i]
                && request["actor"] == job.application.actor().json(),
            "APPLICATION_WRITE"
        );
        let kind = OPS[i];
        let count: u64 = self.ledger.remote.query_row(
            "SELECT count(*) FROM sends WHERE kind=?",
            [kind],
            |r| r.get(0),
        )?;
        ensure!(count == 0, "REMOTE_CONFLICT");
        let live = self.authorize(job)?;
        self.now = live.now;
        Ok((proof, live))
    }

    fn while_active(&self, write: impl FnOnce(u64) -> Result<()>) -> Result<u64> {
        if let Some(permit) = &self.profile.permit {
            return permit.while_active(self.now, write);
        }
        write(self.now)?;
        Ok(self.now)
    }

    fn eligible(&mut self, job: &Job, i: usize) -> Result<()> {
        let (proof, live) = self.recheck_write(job, i)?;
        if i == 3 {
            let candidate = job.candidate()?;
            let status = self.ledger.query(&job.operations[2])?.context("STATUS")?;
            let plan = self.profile.plan();
            let snapshot = json!({"order":self.profile.request["order"],"plan":plan,
                "candidate":{"attempt":job.trials.len(),"head":candidate.head,"tree":candidate.tree,
                            "parents":candidate.parents,"modified":[self.profile.file()],"pr":self.profile.pr()},
                "proof":proof,
                "live":{"repo":self.profile.request["order"]["repo"],"target":"main","pr":self.profile.pr(),"base":self.profile.base,
                  "head":status["body"]["sha"],"tree":candidate.tree,"app":status["app"],"status":status["body"]["state"],
                  "health":self.profile.health(self.now),"epoch":live.epoch,"inputs":live.inputs,"policyDigest":plan["policyDigest"],
                  "receiptDigest":status["body"]["receipt"],"strict":true,"protected":true,"eligible":true,
                  "authorized":true,"withinBudget":job.cost()<=super::BUDGET,"unspent":job.pending().is_none()}});
            let verdict = gate(&snapshot);
            ensure!(verdict == "ALLOW_INTENT", "{verdict}");
        }
        Ok(())
    }

    pub(super) fn ready_to_publish(&mut self, job: &mut Job) -> Result<bool> {
        let Some(permit) = &self.profile.permit else {
            return Ok(true);
        };
        if job.operations.len() < 2 {
            return Ok(true);
        }
        self.now = self.authorize(job)?.now;
        let head = &job.candidate()?.head;
        let ci = job.ci.as_ref().context("MISSING_CI")?;
        ensure!(
            &ci.head == head && !permit.sim.changed_sha,
            "CI_HEAD_CHANGED"
        );
        ensure!(!permit.sim.failed_ci, "CI_FAILED");
        if ci.passed {
            return Ok(true);
        }
        let deadline = ci.started + permit.ci_timeout;
        ensure!(self.now < deadline, "CI_TIMEOUT");
        if self.now < ci.next {
            return Ok(false);
        }
        let ci = job.ci.as_mut().unwrap();
        if self.now - ci.started < permit.sim.ci_delay {
            ci.next = (self.now + 5).min(deadline);
            self.ledger.record(job, self.now, "WAIT_CI")?;
            return Ok(false);
        }
        ci.passed = true;
        self.ledger.record(job, self.now, "CI_PASSED")?;
        Ok(true)
    }

    pub(super) fn claim<'a>(&mut self, job: &'a mut Job) -> Result<Claimed<'a>> {
        let i = job.operations.len();
        ensure!(
            job.pending().is_none()
                && job.phase
                    == if i == 3 {
                        Phase::Published
                    } else {
                        Phase::Publishing
                    },
            "NOT_CLAIMABLE"
        );
        self.eligible(job, i)?;
        let body = hash(&self.request(job, i)?);
        self.now = self.while_active(|at| {
            job.prepare_write()?;
            job.operations.push(Operation {
                kind: OPS[i].into(),
                body,
                claimed_at: at,
                origin: None,
                polls: vec![],
                confirmed: false,
            });
            self.ledger.record(job, at, "CLAIM")
        })?;
        Ok(Claimed(job))
    }

    pub(super) fn publish(&mut self, job: &mut Job) -> Result<()> {
        let claim = self.claim(job)?;
        self.transmit(claim)
    }

    pub(super) fn transmit(&mut self, Claimed(job): Claimed<'_>) -> Result<()> {
        let i = job.operations.len() - 1;
        if let Err(reason) = self.recheck_write(job, i) {
            return self.stop(job, reason);
        }
        self.now = match self.while_active(|_| {
            self.ledger.require_current_claim(job)?;
            job.guard_transmit()?;
            let op = job.pending().context("NOT_CLAIMED")?;
            self.ledger.send(op, &self.applied(job, i)?)
        }) {
            Ok(at) => at,
            Err(error) => {
                self.ledger.require_current_claim(job)?;
                return self.stop(job, error);
            }
        };
        job.operations[i].origin = Some(self.now);
        self.ledger.record(job, self.now, "SENT")?;
        if self
            .profile
            .permit
            .as_ref()
            .is_some_and(|p| p.sim.lose_reply.as_deref() == Some(OPS[i]))
        {
            self.ledger.record(job, self.now, "LOST_REPLY")?;
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, job: &mut Job, manual: bool) -> Result<bool> {
        let op = job.pending().context("NOT_PENDING")?;
        if !manual && op.polls.len() >= POLLS.len() {
            return Ok(false);
        }
        let i = job.operations.len() - 1;
        let op = &mut job.operations[i];
        if !manual {
            let origin = *op.origin.get_or_insert(self.now);
            let due = origin + POLLS[op.polls.len()];
            if self.profile.permit.is_some() && self.now < due {
                return Ok(false);
            }
            self.now = self.now.max(due);
            op.polls.push(self.now);
            self.ledger.record(job, self.now, "POLL_SLOT")?;
        }
        let result = self.ledger.query(&job.operations[i]).ok().flatten();
        let Some(value) = result else {
            self.ledger.record(job, self.now, "UNRESOLVED")?;
            return Ok(true);
        };
        if (!job.application.live.truth() && job.application.remote.json() == "NONE")
            || job.operations[i].body != hash(&self.request(job, i)?)
        {
            self.stop(job, anyhow::anyhow!("REMOTE_CONFLICT"))?;
            return Ok(false);
        }
        if value == json!({"denied":true}) {
            job.stopped = Some("DENIED".into());
            self.ledger.record(job, self.now, "DENIED")?;
            return Ok(false);
        }
        let Ok(consistent) = self.matches(job, i, &value) else {
            self.ledger.record(job, self.now, "MISSING_EVIDENCE")?;
            return Ok(true);
        };
        if !consistent {
            self.stop(job, anyhow::anyhow!("REMOTE_CONFLICT"))?;
            return Ok(false);
        }
        job.operations[i].confirmed = true;
        if i == 1 && self.profile.permit.is_some() {
            job.ci = Some(super::ledger::Ci {
                started: self.now,
                next: self.now,
                head: job.candidate()?.head.clone(),
                passed: false,
            });
        }
        if i == 3 {
            let merged: Commit = serde_json::from_value(value["merge"].clone())?;
            job.observation = Some(observation::Plan {
                key: self.profile.key(),
                merge: merged.head.clone(),
                revision: hash(&self.profile.revision["plan"]["observation"]),
                confirmed_at: self.now,
                deadline: self
                    .now
                    .checked_add(
                        self.profile.revision["plan"]["observation"]["durationSeconds"]
                            .as_u64()
                            .context("OBSERVATION_PERIOD")?,
                    )
                    .context("OBSERVATION_OVERFLOW")?,
                delegated: self.profile.permit.is_some(),
            });
            job.merge = Some(merged);
        }
        self.ledger.record(job, self.now, "CONFIRM")?;
        Ok(true)
    }
}
