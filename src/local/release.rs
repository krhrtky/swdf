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

impl Factory {
    fn request(&self, job: &Job, i: usize) -> Result<Value> {
        let c = job.candidate()?;
        let plan = self.profile.plan();
        let receipt = &job.receipt.as_ref().context("RECEIPT")?["data"]["receiptDigest"];
        let reference = "refs/heads/swdf/101/PAGER-17-R2";
        let body = match i {
            0 => json!({"ref":reference,"sha":c.head}),
            1 => {
                json!({"head":reference,"base":"main","workId":"PAGER-17-R2","digest":plan["orderDigest"],"receipt":receipt})
            }
            2 => {
                json!({"sha":c.head,"context":"swdf/verified-v1","state":"success","receipt":receipt})
            }
            3 => json!({"number":17,"sha":c.head,"merge_method":"merge"}),
            _ => anyhow::bail!("INVALID_OPERATION"),
        };
        Ok(
            json!({"repo":101,"operation":OPS[i],"actor":(["publisher","publisher","verifier","merger"][i]),"body":body}),
        )
    }

    fn applied(&self, job: &Job, i: usize) -> Result<Value> {
        let mut value = self.request(job, i)?;
        match i {
            1 => {
                value["pr"] = json!(17);
                value["head"] = json!(job.candidate()?.head);
            }
            2 => value["app"] = json!(42),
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

    fn eligible(&self, job: &Job, i: usize) -> Result<()> {
        self.authorize(job)?;
        let proof = self.proof(job)?;
        let candidate = job.candidate()?;
        ensure!(
            i < 4 && job.operations[..i].iter().all(|op| op.confirmed),
            "PREDECESSOR"
        );
        self.verify_confirmations(job)?;
        let kind = OPS[i];
        let count: u64 = self.ledger.remote.query_row(
            "SELECT count(*) FROM sends WHERE kind=?",
            [kind],
            |r| r.get(0),
        )?;
        ensure!(count == 0, "REMOTE_CONFLICT");
        if i == 3 {
            let status = self.ledger.query(&job.operations[2])?.context("STATUS")?;
            let plan = self.profile.plan();
            let snapshot = json!({"order":self.profile.request["order"],"plan":plan,
                "candidate":{"attempt":job.trials.len(),"head":candidate.head,"tree":candidate.tree,
                            "parents":candidate.parents,"modified":["src/pager.ts"],"pr":17},
                "proof":proof,
                "live":{"repo":101,"target":"main","pr":17,"base":self.profile.base,
                  "head":status["body"]["sha"],"tree":candidate.tree,"app":status["app"],"status":status["body"]["state"],
                  "health":self.profile.health(self.now),"epoch":1,"inputs":plan["inputs"],"policyDigest":plan["policyDigest"],
                  "receiptDigest":status["body"]["receipt"],"strict":true,"protected":true,"eligible":true,
                  "authorized":true,"withinBudget":job.cost()<=super::BUDGET,"unspent":job.pending().is_none()}});
            let verdict = gate(&snapshot);
            ensure!(verdict == "ALLOW_INTENT", "{verdict}");
        }
        Ok(())
    }

    pub(super) fn claim(&self, job: &mut Job) -> Result<()> {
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
        job.operations.push(Operation {
            kind: OPS[i].into(),
            body: hash(&self.request(job, i)?),
            claimed_at: self.now,
            origin: None,
            polls: vec![],
            confirmed: false,
        });
        if i == 3 {
            job.phase = Phase::Issued;
        }
        self.ledger.record(job, self.now, "CLAIM")
    }

    pub(super) fn publish(&self, job: &mut Job) -> Result<()> {
        self.claim(job)?;
        self.authorize(job)?;
        let i = job.operations.len() - 1;
        let op = job.pending().context("NOT_CLAIMED")?;
        ensure!(op.body == hash(&self.request(job, i)?), "REQUEST_MISMATCH");
        self.ledger.send(op, &self.applied(job, i)?)?;
        job.operations[i].origin = Some(self.now);
        self.ledger.record(job, self.now, "SENT")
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
            self.now = self.now.max(origin + POLLS[op.polls.len()]);
            op.polls.push(self.now);
            self.ledger.record(job, self.now, "POLL_SLOT")?;
        }
        let result = self.ledger.query(&job.operations[i]).ok().flatten();
        let Some(value) = result else {
            job.phase = Phase::Unknown;
            self.ledger.record(job, self.now, "UNRESOLVED")?;
            return Ok(true);
        };
        if value == json!({"denied":true}) {
            job.phase = Phase::Held;
            job.stopped = Some("DENIED".into());
            self.ledger.record(job, self.now, "DENIED")?;
            return Ok(false);
        }
        let Ok(consistent) = self.matches(job, i, &value) else {
            job.phase = Phase::Unknown;
            self.ledger.record(job, self.now, "MISSING_EVIDENCE")?;
            return Ok(true);
        };
        if !consistent || job.operations[i].body != hash(&self.request(job, i)?) {
            job.phase = Phase::Incident;
            job.stopped = Some("REMOTE_CONFLICT".into());
            self.ledger.record(job, self.now, "INCIDENT")?;
            return Ok(false);
        }
        job.operations[i].confirmed = true;
        job.phase = match i {
            0 | 1 => Phase::Publishing,
            2 => Phase::Published,
            3 => {
                let merged: Commit = serde_json::from_value(value["merge"].clone())?;
                job.observation = Some(observation::Plan {
                    key: "101/PAGER-17-R2".into(),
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
                    delegated: false,
                });
                job.merge = Some(merged);
                Phase::Merged
            }
            _ => unreachable!(),
        };
        self.ledger.record(job, self.now, "CONFIRM")?;
        Ok(true)
    }
}
