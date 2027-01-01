mod application;
pub mod autonomy;
mod checks;
mod git;
mod ledger;
mod profile;
mod release;

use crate::{
    assessment::observation,
    contract::{self, hash},
    pager, readiness,
};
use anyhow::{Context, Result, bail, ensure};
use git::Repository;
use ledger::{Job, Ledger, Phase, Trial};
#[cfg(test)]
use profile::EXPIRY;
use profile::{BUDGET, CAP, Profile, START};
use ring::signature::KeyPair;
use serde_json::{Value, json};
use std::path::Path;

struct Factory {
    ledger: Ledger,
    product: Repository,
    profile: Profile,
    now: u64,
}

impl Factory {
    fn open(dir: &Path) -> Result<Self> {
        let (mut ledger, init) = Ledger::open(dir)?;
        let product = Repository::open(dir, init)?;
        let base = if init {
            product
                .freeze(
                    &checks::source(checks::ORIGINAL),
                    None,
                    "refs/heads/main",
                    "Reproduce an invalid final transition\n",
                )?
                .head
        } else {
            ledger.envelope()?["data"]["order"]["base"]
                .as_str()
                .context("BASE")?
                .to_owned()
        };
        let profile = Profile::new(&base)?;
        let now = if init {
            START
        } else {
            ledger.last_time()?.max(START)
        };
        if init {
            checks::preflight(&product.source(&base)?)?;
            let approval = profile::sign(&profile.request, "maintainer");
            let registration = readiness::register(
                &approval,
                profile::mock_key("maintainer").public_key().as_ref(),
                &profile.request,
                &current(&profile, now, &profile.health(now)),
                None,
            )?;
            ensure!(
                registration == readiness::Registration::Queue,
                "NOT_SCHEDULED"
            );
            ledger.register(&approval, now)?;
        }
        Ok(Self {
            ledger,
            product,
            profile,
            now,
        })
    }

    fn authorize(&self, job: &Job) -> Result<profile::Live> {
        ensure!(job.stopped.is_none(), "STOPPED");
        let delegated = self
            .profile
            .permit
            .as_ref()
            .map(|p| p.guard(self.now))
            .transpose()?;
        let envelope = self.ledger.envelope()?;
        ensure!(envelope["data"] == self.profile.request, "REQUEST_MISMATCH");
        let live = match delegated {
            Some(live) => live,
            None => self.profile.local_live(self.now, &envelope)?,
        };
        let now = live.now;
        ensure!(live.inputs == self.profile.plan()["inputs"], "STALE");
        ensure!(self.product.tip()? == self.profile.base, "BASE_MISMATCH");
        if let Some(at) = job.accepted_at {
            ensure!(now >= at && now - at < 1800, "EXPIRED");
        }
        let decision = readiness::admit(
            &envelope,
            profile::mock_key(self.profile.signer())
                .public_key()
                .as_ref(),
            &readiness::Current {
                epoch: live.epoch,
                ..current(&self.profile, now, &self.profile.health(now))
            },
            readiness::Trigger::Scan,
            readiness::Slot::Free,
        )?;
        ensure!(decision == readiness::Admission::Admit, "BLOCKED");
        Ok(live)
    }

    fn input(&self, job: &Job, attempt: usize) -> Result<Vec<u8>> {
        let last = job
            .trials
            .iter()
            .take(attempt - 1)
            .enumerate()
            .rev()
            .find(|(_, t)| !t.failures.is_empty());
        let previous = if let Some((i, trial)) = last {
            let messages = self.profile.feedback()?;
            let feedback = messages
                .into_iter()
                .filter(|(id, _)| {
                    trial
                        .failures
                        .iter()
                        .any(|s| s.contains(&format!("-{id}/")))
                })
                .map(|(id, message)| json!({"id":id,"message":message}))
                .collect::<Vec<_>>();
            ensure!(!feedback.is_empty(), "NO_PUBLIC_FEEDBACK");
            json!({"attempt":i+1,"changes":trial.answer.as_ref().context("ANSWER")?["changes"],"feedback":feedback})
        } else {
            Value::Null
        };
        self.profile.input(attempt, previous)
    }

    fn reserve(&self, job: &mut Job) -> Result<()> {
        let live = self.authorize(job)?;
        if !job.trials.is_empty() {
            job.repair()?;
            self.candidate_evidence(job)?;
        }
        ensure!(job.cost() + CAP <= BUDGET, "BUDGET");
        let input = self.input(job, job.trials.len() + 1)?;
        let trial = Trial {
            input: profile::digest(&input),
            cost: CAP,
            ..Default::default()
        };
        job.trials.push(trial);
        self.ledger.record(job, live.now, "RESERVE")
    }

    fn reserved_input(&self, job: &Job) -> Result<Vec<u8>> {
        let trial = job.trials.last().context("RESERVATION")?;
        ensure!(job.accepted_at.is_some(), "NOT_ADMITTED");
        job.check_budget()?;
        let bytes = self.input(job, job.trials.len())?;
        ensure!(profile::digest(&bytes) == trial.input, "INPUT_MISMATCH");
        Ok(bytes)
    }

    fn build(&self, job: &mut Job, answers: &[Value]) -> Result<()> {
        self.authorize(job)?;
        self.reserved_input(job)?;
        let a = job.trials.len();
        let trial = job.trials.last().context("RESERVATION")?;
        if trial.answer.is_none() {
            ensure!(!trial.launched, "NO_ANSWER");
            job.trials[a - 1].launched = true;
            self.ledger.record(job, self.now, "LAUNCH")?;
            let answer = answers.get(a - 1).context("NO_ANSWER")?;
            ensure!(contract::canonical(answer).len() <= 131072, "OUTPUT_LIMIT");
            self.profile.expression(answer)?;
            job.trials[a - 1].answer = Some(answer.clone());
            self.ledger.record(job, self.now, "ANSWER")?;
        }
        let answer = self.ledger.require_answer(job)?;
        let expr = self.profile.expression(answer)?;
        let key = self.profile.key();
        let message = format!(
            "Apply verified change for {key}\n\n{} attempt {a}\n",
            self.profile.plan()["orderDigest"].as_str().context("D")?
        );
        job.guard_freeze()?;
        let candidate = self.product.freeze_at(
            self.profile.file(),
            &self.profile.source(expr)?,
            &self.profile.base,
            &format!("refs/swdf/{key}/{a}"),
            &message,
        )?;
        job.trials[a - 1].candidate = Some(candidate);
        self.ledger.record(job, self.now, "FREEZE")
    }

    fn binding(&self, job: &Job) -> Result<(String, String)> {
        self.reserved_input(job)?;
        let answer = self.ledger.require_answer(job)?;
        self.profile.expression(answer)?;
        let candidate = job.candidate()?;
        let reference = format!("refs/swdf/{}/{}", self.profile.key(), job.trials.len());
        ensure!(self.product.pinned(&reference, candidate)?, "IMMUTABLE_REF");
        ensure!(
            self.product.read(&candidate.head)? == *candidate
                && candidate.parents == [self.profile.base.as_str()],
            "PARENT"
        );
        self.product
            .verify_scope(&self.profile.base, &candidate.head, self.profile.file())?;
        let source = self
            .product
            .source_at(&candidate.head, self.profile.file())?;
        ensure!(
            answer["changes"][0]["content"] == source,
            "CANDIDATE_MISMATCH"
        );
        let plan = self.profile.plan();
        let binding = hash(&json!([
            plan["orderDigest"],
            plan["policyDigest"],
            job.trials.len(),
            candidate.head,
            candidate.tree
        ]));
        Ok((binding, source))
    }

    fn verify(&self, job: &mut Job) -> Result<()> {
        self.authorize(job)?;
        let (binding, original) = self.binding(job)?;
        let verdict = self.profile.verify_candidate(&original)?;
        let root = self.ledger.archive(&binding, &verdict.evidence)?;
        let a = job.trials.len();
        job.trials[a - 1].evidence = Some(root);
        if !verdict.failures.is_empty() {
            let repeated = job.trials[..a - 1].iter().any(|t| {
                t.candidate.as_ref().map(|c| &c.tree)
                    == job.trials[a - 1].candidate.as_ref().map(|c| &c.tree)
                    && t.failures == verdict.failures
            });
            job.trials[a - 1].failures = verdict.failures;
            ensure!(verdict.repairable, "OUTSIDE_CHANGE");
            ensure!(!repeated, "REPEATED");
            return self.reserve(job);
        }
        let proof = self.profile.proof(&binding, &verdict.evidence)?;
        let data = profile::receipt(&binding, &contract::receipt_digest(&proof));
        job.receipt = Some(profile::sign(&data, "verifier"));
        if let Err(error) = self.proof(job) {
            job.receipt = None;
            return Err(error);
        }
        self.ledger.record(job, self.now, "HANDOFF")
    }

    fn candidate_evidence(&self, job: &Job) -> Result<(String, Value)> {
        let (binding, source) = self.binding(job)?;
        let trial = job.trials.last().context("NO_TRIAL")?;
        let root = trial.evidence.as_deref().context("NO_EVIDENCE")?;
        let evidence = self.ledger.evidence(&binding, root)?;
        ensure!(
            evidence["measured"]["source"] == source,
            "CANDIDATE_MISMATCH"
        );
        ensure!(
            evidence["measured"]["failures"] == json!(trial.failures),
            "EVIDENCE_MISMATCH"
        );
        Ok((binding, evidence))
    }

    fn proof(&self, job: &Job) -> Result<Value> {
        let (binding, evidence) = self.candidate_evidence(job)?;
        let proof = self.profile.proof(&binding, &evidence)?;
        let expected = profile::receipt(&binding, &contract::receipt_digest(&proof));
        profile::confirm_receipt(job.receipt.as_ref().context("MISSING_RECEIPT")?, &expected)?;
        Ok(proof)
    }

    fn verify_record(&self, job: &Job) -> Result<()> {
        let envelope = self.ledger.envelope()?;
        contract::verify_approval(
            &envelope,
            profile::mock_key(self.profile.signer())
                .public_key()
                .as_ref(),
        )?;
        ensure!(envelope["data"] == self.profile.request, "REQUEST_MISMATCH");
        if job.receipt.is_some() || !job.operations.is_empty() {
            self.proof(job)?;
        }
        self.verify_confirmations(job)?;
        if job.phase == Phase::Merged {
            let plan = job.observation.as_ref().context("MISSING_PLAN")?;
            let merged = job.merge.as_ref().context("MISSING_MERGE")?;
            let observation = &self.profile.revision["plan"]["observation"];
            let duration = observation["durationSeconds"]
                .as_u64()
                .context("OBSERVATION_PERIOD")?;
            ensure!(
                plan.key == self.profile.key()
                    && plan.merge == merged.head
                    && plan.revision == hash(observation)
                    && plan.delegated == self.profile.permit.is_some()
                    && plan.confirmed_at == self.ledger.last_confirmation()?
                    && plan.deadline.checked_sub(plan.confirmed_at) == Some(duration),
                "OBSERVATION_PLAN"
            );
        } else {
            ensure!(
                job.observation.is_none() && job.merge.is_none(),
                "PREMATURE_OBSERVATION"
            );
        }
        Ok(())
    }

    fn stop(&self, job: &mut Job, error: anyhow::Error) -> Result<()> {
        let reason = error.to_string();
        let event = match reason.as_str() {
            "REMOTE_CONFLICT" | "ANSWER_MISMATCH" | "CANDIDATE_MISMATCH" | "EVIDENCE_MISMATCH"
            | "IMMUTABLE_REF" => "INCIDENT",
            _ if job.pending().is_some() => "UNRESOLVED",
            _ => "HELD",
        };
        job.stopped = Some(reason);
        let at = self.profile.permit.as_ref().map_or(self.now, |p| p.now());
        self.ledger.record(job, at, event)
    }

    fn drive(&mut self, answers: &[Value]) -> Result<Job> {
        let mut job = self.ledger.load()?;
        if matches!(job.phase, Phase::Held | Phase::Merged | Phase::Incident) {
            return Ok(job);
        }
        if job.phase == Phase::Build
            && job.trials.len() > answers.len()
            && job.trials.last().is_some_and(|t| !t.launched)
        {
            return Ok(job);
        }
        if let Some(op) = job.pending() {
            if op.polls.len() >= 4 {
                if job.phase != Phase::Unknown {
                    self.ledger.record(&mut job, self.now, "UNRESOLVED")?;
                }
                return Ok(job);
            }
            self.now = self
                .now
                .max(op.polls.last().copied().unwrap_or(op.claimed_at));
            if self.profile.permit.is_some() {
                self.ledger.record(&mut job, self.now, "TAKEOVER")?;
                self.poll(&mut job, false)?;
                return Ok(job);
            }
        }
        self.ledger.record(&mut job, self.now, "TAKEOVER")?;
        loop {
            if let Some(permit) = &self.profile.permit {
                self.now = permit.now();
                if job.phase == Phase::Unknown && job.pending().is_some() {
                    break;
                }
            }
            let result = match job.phase {
                Phase::Held | Phase::Incident | Phase::Merged => break,
                Phase::Queued => self.authorize(&job).and_then(|live| {
                    self.now = live.now;
                    job.accepted_at = Some(live.now);
                    self.ledger.record(&mut job, self.now, "ADMIT")
                }),
                Phase::Admitted => self
                    .product
                    .source_at(&self.profile.base, self.profile.file())
                    .and_then(|src| self.profile.preflight(&src))
                    .and_then(|()| self.reserve(&mut job)),
                Phase::Build
                    if job.trials.len() > answers.len()
                        && job.trials.last().is_some_and(|trial| !trial.launched) =>
                {
                    break;
                }
                Phase::Build => self.build(&mut job, answers),
                Phase::Verify => self.verify(&mut job),
                _ if job.pending().is_some() => {
                    if !self.poll(&mut job, false)? {
                        break;
                    }
                    Ok(())
                }
                Phase::Publishing | Phase::Published => match self.ready_to_publish(&mut job) {
                    Ok(true) => self.publish(&mut job),
                    Ok(false) => break,
                    Err(error) => Err(error),
                },
                _ => bail!("INVALID_STATE"),
            };
            if let Err(error) = result {
                let saved = self.ledger.load()?;
                if saved.pending().is_some() {
                    return Err(error);
                }
                if saved.version != job.version || saved.generation != job.generation {
                    return Err(error);
                }
                self.stop(&mut job, error)?;
                break;
            }
        }
        Ok(job)
    }
}

fn current<'a>(profile: &'a Profile, now: u64, health: &'a Value) -> readiness::Current<'a> {
    readiness::Current {
        now,
        generation: profile.plan()["qualification"]["generation"]
            .as_u64()
            .unwrap(),
        epoch: profile.plan()["epoch"].as_u64().unwrap(),
        base: &profile.base,
        revision: profile.request["revision"].as_str().unwrap(),
        revoked: false,
        owner_limit: profile.request["expiresAt"].as_u64().unwrap(),
        observation_deadline: profile.request["expiresAt"].as_u64().unwrap(),
        health,
    }
}

pub fn demo_answers() -> Vec<Value> {
    vec![
        checks::answer(checks::BAD),
        checks::answer(&pager::good_expression()),
    ]
}

pub fn run(dir: &Path, answers: &[Value]) -> Result<Value> {
    ensure!((1..=3).contains(&answers.len()), "EXPECTED_1_TO_3_ANSWERS");
    let mut factory = Factory::open(dir)?;
    let job = factory.drive(answers)?;
    if job.phase == Phase::Merged {
        factory.verify_record(&job)?;
    }
    factory.ledger.summary(&job, factory.now)
}

pub fn next_input(dir: &Path) -> Result<Vec<u8>> {
    let mut factory = Factory::open(dir)?;
    let saved = factory.ledger.load()?;
    let job = match saved.phase {
        Phase::Queued | Phase::Admitted => factory.drive(&[])?,
        Phase::Build => saved,
        _ => bail!("NO_PENDING_INPUT"),
    };
    factory.authorize(&job)?;
    let trial = job.trials.last().context("NO_RESERVATION")?;
    ensure!(!trial.launched, "ALREADY_LAUNCHED");
    factory.reserved_input(&job)
}

pub fn inspect(dir: &Path) -> Result<Value> {
    ensure!(dir.join("ledger.db").is_file(), "MISSING_LEDGER");
    let factory = Factory::open(dir)?;
    let job = factory.ledger.load()?;
    factory.verify_record(&job)?;
    factory.ledger.summary(&job, factory.now)
}

pub fn reconcile(dir: &Path) -> Result<Value> {
    ensure!(dir.join("ledger.db").is_file(), "MISSING_LEDGER");
    let mut factory = Factory::open(dir)?;
    let mut job = factory.ledger.load()?;
    ensure!(job.phase == Phase::Unknown, "NO_UNKNOWN_OPERATION");
    factory.poll(&mut job, true)?;
    factory.ledger.summary(&job, factory.now)
}

pub fn follow_up(dir: &Path, views: u64, invalid: u64, forward: bool) -> Result<Value> {
    ensure!(invalid <= views && views < (1 << 53), "INVALID_SAMPLE");
    ensure!(dir.join("ledger.db").is_file(), "MISSING_LEDGER");
    let factory = Factory::open(dir)?;
    let mut job = factory.ledger.load()?;
    factory.verify_record(&job)?;
    let plan = job.observation.clone().context("NOT_MERGED")?;
    let observation = &factory.profile.revision["plan"]["observation"];
    let finding = if !forward {
        observation::Finding::Miss
    } else if invalid
        > observation["maxInvalidTransitions"]
            .as_u64()
            .context("OBSERVATION_LIMIT")?
    {
        observation::Finding::Unmet
    } else if views
        < observation["minimumLastPageViews"]
            .as_u64()
            .context("OBSERVATION_SAMPLE")?
    {
        observation::Finding::Inconclusive
    } else {
        observation::Finding::Met
    };
    let now = plan.deadline;
    let report = observation::Report {
        id: format!("sample-{views}-{invalid}-{forward}"),
        key: plan.key,
        merge: plan.merge,
        revision: plan.revision,
        observed_at: now - 1,
        received_at: now - 1,
        authenticated: true,
        result: finding,
    };
    if !job.reports.iter().any(|prev| prev.id == report.id) {
        job.reports.push(report);
        if matches!(job.outcome(now), Some(observation::Outcome::Suspended)) {
            job.stopped = Some("SUSPENDED".to_owned());
        }
        factory.ledger.record(&mut job, now, "OBSERVE")?;
    }
    factory.ledger.summary(&job, now)
}

#[cfg(test)]
mod tests;
