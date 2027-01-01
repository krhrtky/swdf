mod execution;
mod feedback;
mod issue;
mod policy;
mod publisher;
mod registry;
mod store;

use super::*;
use crate::discovery::publication::{self, DevelopmentRepo};
use crate::{
    assessment::selection::{self, Decision, Eligibility, Scope},
    discovery::{
        FetchedIssue, IssueRef, IssueSnapshot,
        delegated::{self, Exclusion},
    },
};
use issue::{CheckedIssue, IssueWait, WaitingIssue};
pub(super) use policy::Permit;
use policy::{Grant, Settings, Simulation, check_signature};
use publisher::Publisher;
use registry::Registry;
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use store::{Assignment, Store};

#[derive(Clone, Copy)]
enum Clock {
    System,
    #[cfg(test)]
    Fixed(u64),
    #[cfg(test)]
    Fixture(fn() -> u64),
}
impl Clock {
    fn now(self) -> u64 {
        match self {
            Self::System => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |t| t.as_secs()),
            #[cfg(test)]
            Self::Fixed(t) => t,
            #[cfg(test)]
            Self::Fixture(now) => now(),
        }
    }
}

fn read_json(path: &Path) -> Result<Value> {
    let info = path.symlink_metadata()?;
    ensure!(
        info.is_file() && info.len() <= 4 * 1024 * 1024,
        "UNSAFE_INPUT"
    );
    contract::parse(&fs::read(path)?)
}
fn simulation(root: &Path) -> Result<Simulation> {
    Ok(serde_json::from_value(read_json(
        &root.join("simulation.json"),
    )?)?)
}
fn lock(dir: &Path) -> Result<File> {
    let file = lock_file(dir, "scheduler.lock")?;
    flock(&file, FlockOperation::LockExclusive)?;
    Ok(file)
}

fn runner_lock(dir: &Path) -> Result<File> {
    let file = lock_file(dir, "runner.lock")?;
    flock(&file, FlockOperation::NonBlockingLockExclusive).context("INSTANCE_ALREADY_RUNNING")?;
    Ok(file)
}

fn lock_file(dir: &Path, name: &str) -> Result<File> {
    let path = dir.join(name);
    ensure!(!dir.is_symlink() && !path.is_symlink(), "UNSAFE_LOCK");
    let file = OpenOptions::new()
        .write(true)
        .read(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    ensure!(file.metadata()?.is_file(), "UNSAFE_LOCK");
    Ok(file)
}

pub fn init(dir: &Path, config: Option<&Path>) -> Result<Value> {
    let config = match config {
        None => contract::parse(include_bytes!(
            "../../domain/autonomy/autonomy.example.json"
        ))?,
        Some(path) => read_json(path)?,
    };
    setup(
        dir,
        serde_json::from_value(config)?,
        Clock::System,
        Origin::Github,
    )
}

#[derive(Clone, Copy)]
enum Origin {
    Github,
    #[cfg(test)]
    Fixture(fn(&str, u64) -> Result<String>),
}

impl Origin {
    fn registry(self, _dir: &Path, node_id: &str) -> Result<Registry> {
        match self {
            Self::Github => Registry::lock(node_id),
            #[cfg(test)]
            Self::Fixture(_) => Registry::lock_at(_dir, node_id),
        }
    }

    fn prepare(
        self,
        dir: &Path,
        settings: &mut Settings,
        clock: Clock,
    ) -> Result<(String, Option<String>, Option<Registry>)> {
        let Some(name) = &settings.repository else {
            let base = Repository::open(dir, true)?.seed(&settings.files())?.head;
            return Ok((base, None, None));
        };
        let deadline = clock.now() + settings.timeout_seconds;
        #[cfg(test)]
        if let Self::Fixture(resolve) = self {
            let id = resolve(name, deadline)?;
            let registry = self.registry(dir, &id)?;
            registry.available(clock.now())?;
            let base = Repository::open(dir, true)?.seed(&settings.files())?.head;
            return Ok((base, Some(id), Some(registry)));
        }
        let repo = publication::resolve(name, deadline)?;
        ensure!(
            settings.repo == 0 || settings.repo == repo.database_id,
            "DEVELOPMENT_REPOSITORY_MISMATCH"
        );
        settings.repo = repo.database_id;
        let registry = self.registry(dir, &repo.node_id)?;
        registry.available(clock.now())?;
        let product = Repository::open(dir, true)?;
        if let Err(error) = product.import_github(name, &repo.head, deadline) {
            fs::remove_dir_all(dir.join("product.git"))?;
            return Err(error);
        }
        Ok((repo.head, Some(repo.node_id), Some(registry)))
    }

    fn check(self, grant: &Grant, deadline: u64) -> Result<()> {
        if let Some(name) = &grant.settings.repository {
            #[cfg(test)]
            if let Self::Fixture(resolve) = self {
                ensure!(
                    Some(resolve(name, deadline)?) == grant.repository_id,
                    "GITHUB_REPOSITORY_CHANGED"
                );
                return Ok(());
            }
            grant.check_repository(&publication::resolve(name, deadline)?)?;
        }
        Ok(())
    }
}

impl Grant {
    fn check_repository(&self, repo: &DevelopmentRepo) -> Result<()> {
        ensure!(
            self.repository_id.as_ref() == Some(&repo.node_id)
                && self.settings.repo == repo.database_id,
            "GITHUB_REPOSITORY_CHANGED"
        );
        ensure!(self.base == repo.head, "GITHUB_BASE_CHANGED");
        Ok(())
    }
}

fn setup(dir: &Path, mut settings: Settings, clock: Clock, origin: Origin) -> Result<Value> {
    settings.bind()?;
    fs::create_dir_all(dir)?;
    let _owner = lock(dir)?;
    if dir.join("factory.db").exists() {
        let db = Store::open(dir)?;
        let grant = db.sealed()?;
        check_signature(&grant, "delegation")?;
        if settings.repository.is_some() && settings.repo == 0 {
            settings.repo = grant["data"]["settings"]["repo"]
                .as_u64()
                .context("EXISTING_DELEGATION")?;
        }
        ensure!(
            grant["data"]["settings"] == json!(settings)
                && grant == read_json(&dir.join("delegation.json"))?,
            "EXISTING_DELEGATION"
        );
        if let Some(id) = grant["data"]["repository_id"].as_str() {
            origin.registry(dir, id)?.verify(dir, &hash(&grant))?;
        }
        return db.summary();
    }
    ensure!(dir.read_dir()?.count() == 1, "NONEMPTY_DIRECTORY");
    let (base, repository_id, registry) = origin.prepare(dir, &mut settings, clock)?;
    let assets = settings.assets();
    let now = clock.now();
    ensure!(now > 0, "CLOCK");
    let feed = settings.feed(now);
    let grant = Grant {
        issued: now,
        expires: now + settings.ttl_seconds,
        repository_id,
        settings,
        base,
        assets,
    };
    let envelope = profile::sign(&json!(grant), "delegation");
    for (name, data) in [
        ("monitor.json", feed),
        ("delegation.json", envelope.clone()),
        ("simulation.json", json!({})),
    ] {
        fs::write(dir.join(name), serde_json::to_vec_pretty(&data)?)?;
    }
    fs::create_dir(dir.join("jobs"))?;
    let db = Store::create(dir, &envelope, now)?;
    if let Some(registry) = registry {
        registry.register(dir, &hash(&envelope), grant.issued, grant.expires)?;
    }
    db.summary()
}

struct Host<'a> {
    dir: &'a Path,
    db: Store,
    grant: Grant,
    authority: String,
    clock: Clock,
    origin: Origin,
    deadline: u64,
    slot: u64,
    read_issue: IssueReader,
    publisher: Publisher,
}

type IssueReader = fn(&IssueRef, u64) -> Result<FetchedIssue>;

impl Host<'_> {
    fn allowed(&self) -> Result<()> {
        self.allowed_at(self.clock.now())
    }
    fn allowed_at(&self, now: u64) -> Result<()> {
        ensure!(now < self.deadline, "SLOT_EXPIRED");
        self.db.allowed(&self.authority, now)
    }
    fn safety(&self) -> Result<()> {
        ensure!(
            self.grant.assets == self.grant.settings.assets(),
            "QUALIFICATION_CHANGED"
        );
        self.db
            .check_signals(&simulation(self.dir)?, self.clock.now())?;
        self.audit_completed()?;
        self.allowed()?;
        self.origin
            .check(&self.grant, self.deadline.min(self.grant.expires))?;
        self.allowed()
    }
    fn evaluate(
        &self,
        prior: &Value,
        at: u64,
        recheck: Option<(&Assignment, &Value)>,
    ) -> Result<(Value, usize)> {
        let settings = &self.grant.settings;
        let product = Repository::open(self.dir, false)?;
        let base = product.tip()?;
        let mut exclusions = BTreeMap::new();
        let mut expected = self.grant.base.clone();
        let mut referrals = BTreeMap::new();
        for row in self.db.orders()? {
            if row["number"].as_u64() == recheck.map(|(row, _)| row.number) {
                continue;
            }
            ensure!(
                row["active"] == false
                    && row["job"]["base"] == expected
                    && (row["job"]["outcome"] == "OBSERVED"
                        || row["job"]["outcome"] == "REEVALUATE"),
                "PENDING_RESULT"
            );
            if row["job"]["outcome"] == "REEVALUATE" {
                let old = settings.entry(row["id"].as_str().context("NO_PROFILE")?)?;
                for entry in &settings.profiles {
                    if entry.rule.goal == old.rule.goal
                        && entry.api.behavior != old.api.behavior
                        && entry.rule.hypothesis != old.rule.hypothesis
                    {
                        referrals.insert(entry.rule.id.clone(),json!({"from":row["key"],"merge":row["job"]["merge"]["head"],
                            "evidence":hash(&row["job"]["probes"]),"goal":old.rule.goal,"version":settings.version}));
                    }
                }
            }
            expected = row["job"]["merge"]["head"]
                .as_str()
                .context("MERGE")?
                .into();
            exclusions.insert(
                row["id"].as_str().context("ID")?.to_owned(),
                Exclusion::Rule(Eligibility::AlreadyProcessed),
            );
        }
        ensure!(expected == base, "BASE_MISMATCH");
        let mut issues = BTreeMap::new();
        let mut issue_waits = BTreeMap::new();
        let mut issue_reads = BTreeSet::new();
        let mut source_checks = BTreeMap::new();
        for entry in &settings.profiles {
            let Some(reference) = self.grant.reference(entry, &self.db)? else {
                continue;
            };
            let id = &entry.rule.id;
            if exclusions.contains_key(id) {
                if prior["issues"][id].is_object() {
                    issues.insert(
                        id,
                        CheckedIssue::restore(
                            &prior["issues"][id],
                            &reference,
                            self.grant.repository_id.as_deref(),
                        )?,
                    );
                }
                continue;
            }
            // 再認可では選定時の除外を維持する。選定された Issue の許可には前回の判定を使わない。
            let saved = match recheck {
                Some((row, _)) if row.id == *id => &Value::Null,
                Some((_, recorded)) => recorded,
                None => prior,
            };
            if let Some(waiting) = WaitingIssue::restore(
                saved,
                id,
                &reference,
                self.grant.repository_id.as_deref(),
                &base,
                at,
            )? {
                if let Some(reason) = waiting.source_check {
                    source_checks.insert(id.clone(), reason);
                }
                exclusions.insert(id.clone(), waiting.exclusion);
                issues.insert(id, waiting.issue);
                issue_waits.insert(id, waiting.wait);
                continue;
            }
            issue_reads.insert(id);
            let result = self.grant.assess(
                entry,
                &reference,
                self.read_issue,
                self.deadline.min(self.grant.expires),
            );
            let current = match recheck.filter(|(row, _)| row.id == *id) {
                Some((row, recorded)) => {
                    self.db
                        .recheck_issue(row, recorded, result, self.clock.now())?
                }
                None => result?,
            };
            self.allowed()?;
            current.verify_history(&prior["issues"][id])?;
            if let Some(reason) = current.exclusion() {
                exclusions.entry(id.clone()).or_insert(reason);
            }
            issues.insert(id, current);
        }
        let rules = settings
            .profiles
            .iter()
            .map(|e| e.rule.clone())
            .collect::<Vec<_>>();
        let raw = read_json(&self.dir.join("monitor.json"))?;
        let collect = |excluded: &BTreeMap<String, Exclusion>| {
            delegated::collect_with(
                &raw,
                &prior["source"],
                &settings.source,
                self.clock.now(),
                settings.max_age_seconds,
                &rules,
                |id| excluded.get(id).copied(),
            )
        };
        let batch = collect(&exclusions)?;
        for c in batch
            .candidates
            .iter()
            .filter(|c| c.eligibility == Eligibility::Eligible)
        {
            let api = &settings.entry(&c.id)?.api;
            let src = product.source_if_present(&base, &api.file)?;
            let reason = match src {
                Some(text) if text == api.original() => {
                    api.preflight(&text)?;
                    continue;
                }
                Some(_) => "SOURCE_MISMATCH",
                None => "SOURCE_MISSING",
            };
            source_checks.insert(c.id.clone(), reason);
            exclusions.insert(c.id.clone(), Exclusion::Rule(Eligibility::Defer));
        }
        for id in &issue_reads {
            let current = &issues[id];
            if current.exclusion().is_some() || source_checks.contains_key(*id) {
                issue_waits.insert(*id, IssueWait::next(settings, prior, id, current, at));
            }
        }
        let batch = collect(&exclusions)?;
        let (count, reserved, _) = self.db.usage()?;
        let own = u64::from(recheck.is_some());
        let scope = Scope {
            pending_operation: false,
            authorized: true,
            complete: true,
            occupied: false,
            remaining_orders: settings.max_orders.saturating_sub(count - own),
            remaining_budget: settings.budget.saturating_sub(reserved - BUDGET * own),
            reservation: BUDGET,
        };
        let result = selection::select(scope, &batch.candidates);
        let selected = match &result.decision {
            Decision::Select(id) => batch.candidates.iter().find(|c| &c.id == id),
            _ => None,
        };
        referrals.retain(|id, _| result.ranking.contains(id));
        let selection_reads = match recheck {
            Some((_, recorded)) => recorded["issueReads"].clone(),
            None => json!(issue_reads),
        };
        let proof = json!({"authority":self.authority,"base":base,"at":at,"referrals":referrals,
            "issueReads":selection_reads,"issueWaits":issue_waits,
            "sourceChecks":source_checks,"source":batch.snapshot,"previous":hash(&prior["source"]),"proposals":batch.proposals,"issues":issues,
            "candidates":batch.candidates,"ranking":result.ranking,"excluded":result.excluded,
            "decision":result.decision,"selected":selected,"scope":scope});
        Ok((proof, batch.duplicates))
    }

    fn choose(&self) -> Result<Value> {
        let prior = self.db.scan(None)?;
        let at = self.clock.now();
        let (mut proof, duplicates) = self.evaluate(&prior, at, None)?;
        let publication = self.publish_before_selection(&proof)?;
        if let Some(report) = &publication {
            if proof["selected"].is_null() || report["github"]["profile"] == proof["selected"]["id"]
            {
                proof["decision"] = report["decision"].clone();
                proof["selected"] = Value::Null;
            }
        }
        let selected = &proof["selected"];
        let assignment = if let Some(id) = selected["id"].as_str() {
            let number = self.db.usage()?.0 + 1;
            let selection = hash(&proof);
            Some(Assignment {
                number,
                work: format!("job-{number}-{}", &selection[..16]),
                id: id.into(),
                base: proof["base"].as_str().context("NO_BASE")?.to_owned(),
                at,
                selection,
                impact: selected["impact"].as_u64().context("MISSING_IMPACT")?,
                version: selected["version"].as_u64().context("MISSING_VERSION")?,
            })
        } else {
            None
        };
        let report = match publication {
            Some(report) => Some(report),
            None if assignment.is_some() => None,
            None if proof["decision"] == "HELD" => {
                Some(json!({"decision":"HELD","reason":"LIMIT","duplicates":duplicates}))
            }
            None => Some(json!({"decision":"IDLE","duplicates":duplicates})),
        };
        Store::record_scan(
            self,
            &proof,
            duplicates,
            assignment.as_ref(),
            report.as_ref(),
        )?;
        if let Some(row) = assignment {
            return self.execute_with_feedback(&row, false);
        }
        report.context("MISSING_SCAN_REPORT")
    }
    fn execute_with_feedback(&self, row: &Assignment, manual: bool) -> Result<Value> {
        let mut report = self.execute(row, manual)?;
        if let Some(saved) = self.db.pending_report(self.slot)? {
            report["github"] = saved["github"].clone();
        }
        Ok(report)
    }
    fn next_cycle(&self, finished: u64, report: &Value) -> Result<u64> {
        let settings = &self.grant.settings;
        let normal = finished + settings.interval_seconds;
        let settled = report["settlement"]["done"] == true;
        if !settled
            && report["decision"] != "IDLE"
            && !matches!(
                report["reason"].as_str(),
                Some("GITHUB_PUBLICATION_HELD" | "SCAN_REASON_UNAVAILABLE" | "LIMIT")
            )
            && report["recheckError"].is_null()
        {
            return Ok(normal.min(
                report["wake"]
                    .as_u64()
                    .unwrap_or(u64::MAX)
                    .max(finished + 1),
            ));
        }
        let scan = self.db.scan(None)?;
        if scan["issueWaits"]
            .as_object()
            .is_none_or(|waits| waits.is_empty())
        {
            return Ok(normal);
        }
        // 上限到達時は選定の除外一覧が空になるため、完了済みの規則は注文から確認する。
        let completed = self
            .db
            .assignments()?
            .into_iter()
            .map(|row| row.id)
            .collect::<BTreeSet<_>>();
        let mut earliest = u64::MAX;
        for entry in &settings.profiles {
            let id = &entry.rule.id;
            if completed.contains(id) || settled && report["id"] == *id {
                continue;
            }
            // 統合前の基点で確認したファイルの不備は、新しい基点での待機理由にできない。
            if settled && scan["sourceChecks"][id].is_string() {
                return Ok(normal);
            }
            let Some(at) = scan["issueWaits"][id]["nextCheckAt"].as_u64() else {
                return Ok(normal);
            };
            earliest = earliest.min(at);
        }
        if earliest == u64::MAX {
            return Ok(normal);
        }
        Ok(earliest.max(normal).min(self.grant.expires))
    }

    fn retryable_repository_error(reason: &str) -> bool {
        matches!(
            reason,
            "GITHUB_TOKEN_REQUIRED" | "GITHUB_REPOSITORY_UNAVAILABLE"
        )
    }

    fn enforce_safety(&self) -> Result<()> {
        let Err(error) = self.safety() else {
            return Ok(());
        };
        let reason = error.to_string();
        if !Self::retryable_repository_error(&reason) || self.db.active()?.is_some() {
            self.db.stop(self.clock.now(), &reason)?;
        }
        Err(error)
    }

    fn process(&self, manual: bool) -> Result<Value> {
        let safety = self.enforce_safety();
        if let Some(row) = self.db.active()? {
            return self.execute_with_feedback(&row, manual);
        }
        ensure!(!manual, "NO_ACTIVE_JOB");
        self.allowed()?;
        if let Some(mut report) = self.db.resume_scan(self.slot)? {
            if let Err(error) = safety {
                let reason = error.to_string();
                if !Self::retryable_repository_error(&reason) {
                    return Err(error);
                }
                report["recheckError"] = json!(reason);
                if report["decision"] == "IDLE" {
                    report["decision"] = json!("HELD");
                    report["reason"] = json!(reason);
                }
            }
            return Ok(report);
        }
        safety?;
        self.choose()
    }
}

fn tick(dir: &Path, clock: Clock) -> Result<Value> {
    cycle(dir, clock, false)
}

pub fn reconcile(dir: &Path) -> Result<Value> {
    cycle(dir, Clock::System, true)
}

fn cycle(dir: &Path, clock: Clock, manual: bool) -> Result<Value> {
    cycle_with_publisher(
        dir,
        clock,
        manual,
        IssueRef::fetch,
        Publisher::github(),
        Origin::Github,
    )
}

#[cfg(test)]
fn cycle_with_reader(
    dir: &Path,
    clock: Clock,
    manual: bool,
    read_issue: IssueReader,
) -> Result<Value> {
    cycle_with_publisher(
        dir,
        clock,
        manual,
        read_issue,
        Publisher::github(),
        Origin::Fixture(tests::repository_id),
    )
}

fn cycle_with_publisher(
    dir: &Path,
    clock: Clock,
    manual: bool,
    read_issue: IssueReader,
    publisher: Publisher,
    origin: Origin,
) -> Result<Value> {
    let db = Store::open(dir)?;
    let _owner = lock(dir)?;
    let sealed = db.sealed()?;
    check_signature(&sealed, "delegation")?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let authority = hash(&sealed);
    let instance = grant
        .repository_id
        .as_deref()
        .map(|id| origin.registry(dir, id))
        .transpose()?;
    let now = clock.now();
    if let Some(registry) = &instance {
        if let Err(error) = registry.verify(dir, &authority) {
            db.stop(now, &error.to_string())?;
        }
    }
    if manual {
        let row = db.active()?.context("NO_ACTIVE_JOB")?;
        let job = dir.join("jobs").join(&row.work);
        ensure!(job.join("ledger.db").is_file(), "MISSING_LEDGER");
        let (ledger, _) = Ledger::open(&job)?;
        let saved = ledger.load()?;
        ensure!(
            saved.phase == Phase::Unknown && saved.pending().is_some(),
            "NO_UNKNOWN_OPERATION"
        );
    }
    if !manual && db.due()? > now && db.reason()?.is_none() {
        db.watchdog(now, grant.settings.max_delay_seconds)?;
        if db.reason()?.is_none() {
            return db.summary();
        }
    }
    let (slot, deadline) = db.start(now, &grant.settings)?;
    let host = Host {
        dir,
        db,
        grant,
        authority,
        clock,
        origin,
        deadline,
        slot,
        read_issue,
        publisher,
    };
    let result = host.process(manual);
    let mut report = match result {
        Ok(v) => v,
        Err(error) => {
            let reason = error.to_string();
            if host.db.active()?.is_some()
                || matches!(
                    reason.as_str(),
                    "BASE_MISMATCH"
                        | "SLOT_EXPIRED"
                        | "SELECTION_DIGEST"
                        | "PENDING_RESULT"
                        | "DELEGATION_CHANGED"
                        | "DELEGATION_EXPIRED"
                )
            {
                host.db.stop(clock.now(), &reason)?;
            }
            json!({"decision":"HELD","reason":reason})
        }
    };
    if !manual
        && instance
            .as_ref()
            .is_some_and(|r| r.verify(dir, &host.authority).is_ok())
    {
        host.notify_suspension(&mut report);
    }
    let finished = clock.now();
    if finished >= deadline || finished < now {
        host.db.stop(finished, "SLOT_EXPIRED")?;
    }
    let next = if manual && report["decision"] == "RECONCILE" && report["wake"].is_u64() {
        host.db.due()?
    } else {
        host.next_cycle(finished, &report)?
    };
    host.db.finish(slot, finished, next, &report)?;
    host.db.summary()
}

pub fn status(dir: &Path) -> Result<Value> {
    Store::open(dir)?.summary()
}

pub fn stop(dir: &Path) -> Result<Value> {
    let db = Store::open(dir)?;
    db.stop(Clock::System.now(), "REVOKED")?;
    let sealed = db.sealed()?;
    check_signature(&sealed, "delegation")?;
    if let Some(id) = sealed["data"]["repository_id"].as_str() {
        Registry::lock(id)?.release(dir, &hash(&sealed))?;
    }
    db.summary()
}

pub fn monitor(dir: &Path) -> Result<Value> {
    let db = Store::open(dir)?;
    let sealed = db.sealed()?;
    check_signature(&sealed, "delegation")?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let now = Clock::System.now();
    db.watchdog(now, grant.settings.max_delay_seconds)?;
    if let Err(error) = simulation(dir)
        .and_then(|sim| db.check_signals(&sim, now))
        .and_then(|()| db.allowed(&hash(&sealed), now))
    {
        db.stop(now, &error.to_string())?;
    }
    db.summary()
}

pub fn watchdog(dir: &Path) -> Result<Value> {
    loop {
        let state = monitor(dir)?;
        if state["decision"] == "SUSPENDED" {
            return Ok(state);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
pub fn run_loop(dir: &Path, rounds: Option<u64>) -> Result<bool> {
    ensure!(rounds != Some(0), "COUNT");
    let _runner = if Store::open(dir)?.sealed()?["data"]["repository_id"].is_string() {
        Some(runner_lock(dir)?)
    } else {
        None
    };
    for i in 1.. {
        let db = Store::open(dir)?;
        loop {
            let now = Clock::System.now();
            let due = db.due()?;
            if due <= now || db.reason()?.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        drop(db);
        let output = tick(dir, Clock::System)?;
        println!("{}", serde_json::to_string(&output)?);
        let settling = output["decision"] == "SUSPENDED"
            && output["last"]["wake"].is_u64()
            && (output["last"]["decision"] == "RECONCILE"
                || output["last"]["decision"] == "WAIT"
                    && output["orders"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|r| r["active"] == true && r["job"]["phase"] == "MERGED"));
        if rounds == Some(i) || output["decision"] == "SUSPENDED" && !settling {
            return Ok(output["reason"].is_null() && output["decision"] != "SUSPENDED");
        }
        if settling {
            std::thread::sleep(Duration::from_secs(
                output["next"]
                    .as_u64()
                    .unwrap()
                    .saturating_sub(Clock::System.now()),
            ));
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests;
