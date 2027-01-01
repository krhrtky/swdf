use super::*;
use crate::assessment::observation::{Finding, Outcome, Report};
use rusqlite::OptionalExtension;

impl Host<'_> {
    fn validate_selection(&self, row: &Assignment) -> Result<()> {
        self.allowed()?;
        let recorded = self.db.scan(Some(row.number))?;
        ensure!(hash(&recorded) == row.selection, "SELECTION_CHANGED");
        let prior = self
            .db
            .0
            .query_row(
                "SELECT evidence FROM scans WHERE seq < (SELECT seq FROM orders WHERE number=?)
            ORDER BY seq DESC LIMIT 1",
                [row.number],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
            .map(|bytes| contract::parse(&bytes))
            .transpose()?
            .unwrap_or(Value::Null);
        let (fresh, _) = self.evaluate(&prior, row.at, Some((row, &recorded)))?;
        self.allowed()?;
        ensure!(
            fresh == recorded
                && fresh["selected"]["id"] == row.id
                && fresh["selected"]["impact"] == row.impact
                && fresh["selected"]["version"] == row.version
                && fresh["base"] == row.base
                && row.work == format!("job-{}-{}", row.number, &row.selection[..16]),
            "REAUTHORIZATION_FAILED"
        );
        Ok(())
    }

    fn admission(&self, row: &Assignment) -> Result<Factory> {
        let profile = self.profile(row)?;
        let dir = self.dir.join("jobs").join(&row.work);
        let existing = dir.join("ledger.db").exists();
        if !existing {
            self.validate_selection(row)?;
            ensure!(
                !self.db.0.query_row(
                    "SELECT admitted FROM orders WHERE number=?",
                    [row.number],
                    |r| r.get::<_, bool>(0)
                )?,
                "LOST_LEDGER"
            );
        }
        let (mut ledger, new) = Ledger::open(&dir)?;
        let product = Repository::open(self.dir, false)?;
        let now = self.clock.now();
        if new {
            ensure!(product.tip()? == row.base, "BASE_MISMATCH");
            let permit = profile.permit.as_ref().context("NO_DELEGATION")?;
            permit.guard(now)?;
            let approval = profile::sign(&profile.request, "authorizer");
            let current_health = profile.health(now);
            let registration = readiness::register(
                &approval,
                profile::mock_key("authorizer").public_key().as_ref(),
                &profile.request,
                &current(&profile, now, &current_health),
                None,
            )?;
            ensure!(
                registration == readiness::Registration::Queue,
                "NOT_SCHEDULED"
            );
            permit.guard(now)?;
            ledger.register(&approval, now)?;
        }
        let approval = ledger.envelope()?;
        contract::verify_approval(
            &approval,
            profile::mock_key("authorizer").public_key().as_ref(),
        )?;
        ensure!(approval["data"] == profile.request, "APPROVAL_MISMATCH");
        let expected = hash(&approval);
        ensure!(self.db.0.execute("UPDATE orders SET admitted=1,approval=?1 WHERE number=?2 AND (approval IS NULL OR approval=?1)",
            rusqlite::params![expected,row.number])?==1,"APPROVAL_REPLACED");
        ensure!(ledger.last_time()? <= now, "CLOCK_ROLLBACK");
        Ok(Factory {
            ledger,
            product,
            profile,
            now,
        })
    }

    pub(super) fn execute(&self, row: &Assignment, manual: bool) -> Result<Value> {
        let mut factory = self.admission(row)?;
        let mut saved = factory.ledger.load()?;
        let sim = simulation(self.dir)?;
        let mut job = if manual {
            ensure!(saved.phase == Phase::Unknown, "NO_UNKNOWN_OPERATION");
            factory.poll(&mut saved, true)?;
            saved
        } else if saved.phase == Phase::Merged || saved.pending().is_some() {
            factory.drive(&[])?
        } else if self.db.reason()?.is_some() {
            saved
        } else {
            self.validate_selection(row)?;
            let api = &factory
                .profile
                .permit
                .as_ref()
                .context("MISSING_PROFILE")?
                .api;
            let mut answers = vec![api.answer(); 3];
            if sim.bad_first.as_deref() == Some(&row.id) {
                let correct = api.expression(&answers[0])?;
                let defective = if api.behavior == "next" {
                    format!("({correct}) || (p === 1 && n === 1)")
                } else {
                    format!("({correct}) && !(p === 1 && n === 1)")
                };
                answers[0]["changes"][0]["content"] = json!(api.source(&defective));
            }
            match factory.drive(&answers) {
                Ok(job) => job,
                Err(error) => {
                    let latest = factory.ledger.load()?;
                    if latest.pending().is_none() || self.db.reason()?.is_none() {
                        return Err(error);
                    }
                    latest
                }
            }
        };
        let mut wake = None;
        let mut done = false;
        let decision = match job.phase {
            Phase::Merged => {
                factory.verify_record(&job)?;
                let plan = job.observation.clone().context("MISSING_PLAN")?;
                self.db
                    .record_signals(&sim, self.clock.now(), Some(&plan.key))?;
                if job.reports.is_empty() && !sim.missing_observation {
                    let src = factory
                        .product
                        .source_at(&plan.merge, factory.profile.file())?;
                    let observation = factory.profile.permit.as_ref().unwrap().api.observe(&src)?;
                    let time = self.clock.now();
                    let finding = if observation["passed"] != true {
                        Finding::Miss
                    } else if sim.unmet.as_deref() == Some(&row.id) {
                        Finding::Unmet
                    } else {
                        Finding::Met
                    };
                    let evidence = json!({"key":plan.key,"merge":plan.merge,"revision":plan.revision,
                        "observed":time,"values":observation,"result":finding,"source":profile::digest(src.as_bytes())});
                    job.probes.push(profile::sign(&evidence, "observer"));
                    job.reports.push(Report {
                        id: hash(&evidence),
                        key: plan.key.clone(),
                        merge: plan.merge.clone(),
                        revision: plan.revision.clone(),
                        observed_at: time,
                        received_at: time,
                        authenticated: true,
                        result: finding,
                    });
                    factory.ledger.record(&mut job, time, "OBSERVE")?;
                }
                verify_observations(&factory, &job)?;
                let now = self.clock.now();
                match job.outcome(now).context("MISSING_OUTCOME")? {
                    Outcome::Observed => {
                        done = true;
                        "OBSERVED"
                    }
                    Outcome::Reevaluate => {
                        done = true;
                        "REEVALUATE"
                    }
                    Outcome::Wait => {
                        wake = Some(plan.deadline.saturating_sub(1));
                        "WAIT"
                    }
                    Outcome::Overdue => {
                        if job.application.phase.json() == "MERGED" {
                            factory.ledger.record(&mut job, now, "OBSERVE")?;
                        }
                        self.db.stop(now, "OBSERVATION_OVERDUE")?;
                        "OVERDUE"
                    }
                    _ => {
                        self.db.stop(self.clock.now(), "OBSERVATION_FAILED")?;
                        "SUSPENDED"
                    }
                }
            }
            Phase::Incident | Phase::Held => {
                self.db.stop(
                    self.clock.now(),
                    job.stopped.as_deref().unwrap_or("JOB_HELD"),
                )?;
                "SUSPENDED"
            }
            Phase::Unknown => {
                let op = job.pending().context("NO_PENDING_OPERATION")?;
                wake = [0, 5, 30, 120]
                    .get(op.polls.len())
                    .map(|delta| op.origin.unwrap_or(op.claimed_at) + delta);
                "RECONCILE"
            }
            _ if self.db.reason()?.is_some() => "SUSPENDED",
            _ => {
                if let Some(ci) = &job.ci {
                    wake = Some(ci.next);
                }
                "WAIT"
            }
        };
        let summary = job_summary(&factory, &job, self.clock.now())?;
        Ok(
            json!({"decision":decision,"id":row.id,"workId":row.work,"wake":wake,
            "settlement":{"assignment":row,"job":summary,"spent":job.cost(),"done":done}}),
        )
    }

    pub(super) fn audit_completed(&self) -> Result<()> {
        let rows = self.db.orders()?;
        for a in self.db.assignments()? {
            let expected = rows
                .get(a.number.checked_sub(1).context("INVALID_NUMBER")? as usize)
                .context("MISSING_ORDER")?;
            let profile = self.profile(&a)?;
            let dir = self.dir.join("jobs").join(&a.work);
            ensure!(dir.join("ledger.db").is_file(), "LOST_LEDGER");
            let (ledger, new) = Ledger::open(&dir)?;
            ensure!(
                !new && hash(&self.db.scan(Some(a.number))?) == a.selection,
                "MISSING_HISTORY"
            );
            let factory = Factory {
                ledger,
                product: Repository::open(self.dir, false)?,
                profile,
                now: self.clock.now(),
            };
            let job = factory.ledger.load()?;
            factory.verify_record(&job)?;
            verify_observations(&factory, &job)?;
            ensure!(
                job.phase == Phase::Merged
                    && matches!(
                        job.outcome(factory.now),
                        Some(Outcome::Observed | Outcome::Reevaluate)
                    )
                    && expected["job"] == job_summary(&factory, &job, factory.now)?,
                "HISTORY_MISMATCH"
            );
        }
        Ok(())
    }
}

fn job_summary(factory: &Factory, job: &Job, now: u64) -> Result<Value> {
    let mut summary = factory.ledger.summary(job, now)?;
    summary["ci"] = json!(job.ci);
    summary["observation"] = json!(job.observation);
    summary["probes"] = json!(job.probes);
    Ok(summary)
}

fn verify_observations(factory: &Factory, job: &Job) -> Result<()> {
    let plan = job.observation.as_ref().context("MISSING_PLAN")?;
    let src = factory
        .product
        .source_at(&plan.merge, factory.profile.file())?;
    ensure!(job.probes.len() == job.reports.len(), "OBSERVATION_GAP");
    for (probe, report) in job.probes.iter().zip(&job.reports) {
        check_signature(probe, "observer")?;
        let data = &probe["data"];
        ensure!(
            report.id == hash(data)
                && report.authenticated
                && report.merge == plan.merge
                && report.key == plan.key
                && report.revision == plan.revision
                && report.observed_at == report.received_at
                && data["observed"] == report.observed_at
                && data["merge"] == plan.merge
                && data["key"] == plan.key
                && data["revision"] == plan.revision
                && data["result"] == json!(report.result)
                && data["source"] == profile::digest(src.as_bytes())
                && (data["values"]["passed"] == true) == (report.result != Finding::Miss),
            "PROBE_MISMATCH"
        );
    }
    Ok(())
}
