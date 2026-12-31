mod execution;
mod policy;
mod store;

use super::*;
use crate::{
    assessment::selection::{self, Decision, Eligibility, Scope},
    discovery::delegated,
};
pub(super) use policy::Permit;
use policy::{Grant, Settings, Simulation, check_signature};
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
}
impl Clock {
    fn now(self) -> u64 {
        match self {
            Self::System => SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |t| t.as_secs()),
            #[cfg(test)]
            Self::Fixed(t) => t,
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
    let path = dir.join("scheduler.lock");
    ensure!(!dir.is_symlink() && !path.is_symlink(), "UNSAFE_LOCK");
    let file = OpenOptions::new()
        .write(true)
        .read(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    flock(&file, FlockOperation::LockExclusive)?;
    Ok(file)
}

pub fn init(dir: &Path, config: Option<&Path>) -> Result<Value> {
    let config = match config {
        None => contract::parse(include_bytes!("../../spec/autonomy.example.json"))?,
        Some(path) => read_json(path)?,
    };
    setup(dir, serde_json::from_value(config)?, Clock::System)
}

fn setup(dir: &Path, settings: Settings, clock: Clock) -> Result<Value> {
    settings.validate()?;
    fs::create_dir_all(dir)?;
    let _owner = lock(dir)?;
    if dir.join("factory.db").exists() {
        let db = Store::open(dir)?;
        let grant = db.sealed()?;
        check_signature(&grant, "delegation")?;
        ensure!(
            grant["data"]["settings"] == json!(settings)
                && grant == read_json(&dir.join("delegation.json"))?,
            "EXISTING_DELEGATION"
        );
        return db.summary();
    }
    ensure!(dir.read_dir()?.count() == 1, "NONEMPTY_DIRECTORY");
    let assets = settings.assets();
    let base = Repository::open(dir, true)?.seed(&settings.files())?.head;
    let now = clock.now();
    ensure!(now > 0, "CLOCK");
    let feed = settings.feed(now);
    let grant = Grant {
        issued: now,
        expires: now + settings.ttl_seconds,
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
    db.summary()
}

struct Host<'a> {
    dir: &'a Path,
    db: Store,
    grant: Grant,
    authority: String,
    clock: Clock,
    deadline: u64,
    slot: u64,
}

impl Host<'_> {
    fn allowed(&self) -> Result<()> {
        let now = self.clock.now();
        ensure!(now < self.deadline, "SLOT_EXPIRED");
        self.db.allowed(&self.authority, now)?;
        Ok(())
    }
    fn safety(&self) -> Result<()> {
        ensure!(
            self.grant.assets == self.grant.settings.assets(),
            "QUALIFICATION_CHANGED"
        );
        self.db
            .check_signals(&simulation(self.dir)?, self.clock.now())?;
        self.audit_completed()?;
        self.allowed()
    }
    fn evaluate(
        &self,
        prior: &Value,
        at: u64,
        exclude_current: Option<u64>,
    ) -> Result<(Value, usize)> {
        let settings = &self.grant.settings;
        let product = Repository::open(self.dir, false)?;
        let base = product.tip()?;
        let mut exclusions = BTreeMap::new();
        let mut expected = self.grant.base.clone();
        let mut referrals = BTreeMap::new();
        for row in self.db.orders()? {
            if row["number"].as_u64() == exclude_current {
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
                Eligibility::AlreadyProcessed,
            );
        }
        ensure!(expected == base, "BASE_MISMATCH");
        let rules = settings
            .profiles
            .iter()
            .map(|e| e.rule.clone())
            .collect::<Vec<_>>();
        let raw = read_json(&self.dir.join("monitor.json"))?;
        let collect = |excluded: &BTreeMap<String, Eligibility>| {
            delegated::collect(
                &raw,
                prior,
                &settings.source,
                self.clock.now(),
                settings.max_age_seconds,
                &rules,
                excluded,
            )
        };
        let batch = collect(&exclusions)?;
        for c in batch
            .candidates
            .iter()
            .filter(|c| c.eligibility == Eligibility::Eligible)
        {
            let api = &settings.entry(&c.id)?.api;
            let src = product.source_at(&base, &api.file)?;
            if src != api.original() {
                exclusions.insert(c.id.clone(), Eligibility::Defer);
            } else {
                api.preflight(&src)?;
            }
        }
        let batch = collect(&exclusions)?;
        let (count, reserved, _) = self.db.usage()?;
        let own = u64::from(exclude_current.is_some());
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
        let proof = json!({"authority":self.authority,"base":base,"at":at,"referrals":referrals,
            "source":batch.snapshot,"previous":hash(prior),"proposals":batch.proposals,
            "candidates":batch.candidates,"ranking":result.ranking,"excluded":result.excluded,
            "decision":result.decision,"selected":selected,"scope":scope});
        Ok((proof, batch.duplicates))
    }

    fn choose(&self) -> Result<Value> {
        let prior = self.db.scan(None)?;
        let at = self.clock.now();
        let (proof, duplicates) = self.evaluate(&prior["source"], at, None)?;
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
        self.allowed()?;
        self.db.record_scan(
            self.slot,
            &proof,
            duplicates,
            assignment.as_ref(),
            &self.grant.settings,
        )?;
        if let Some(row) = assignment {
            return self.execute(&row, false);
        }
        if proof["decision"] == "HELD" {
            return Ok(json!({"decision":"HELD","reason":"LIMIT","duplicates":duplicates}));
        }
        Ok(json!({"decision":"IDLE","duplicates":duplicates}))
    }
    fn process(&self) -> Result<Value> {
        if let Err(e) = self.safety() {
            self.db.stop(self.clock.now(), &e.to_string())?;
        }
        if let Some(row) = self.db.active()? {
            return self.execute(&row, false);
        }
        self.allowed()?;
        if self.db.scanned(self.slot)? {
            let last = self.db.scan(None)?;
            if last["decision"] == "HELD" {
                return Ok(json!({"decision":"HELD","reason":"LIMIT"}));
            }
            ensure!(last["decision"] == "IDLE", "ORPHAN_SELECTION");
            return Ok(json!({"decision":"IDLE"}));
        }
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
    let db = Store::open(dir)?;
    let _owner = lock(dir)?;
    let sealed = db.sealed()?;
    check_signature(&sealed, "delegation")?;
    let grant: Grant = serde_json::from_value(sealed["data"].clone())?;
    let now = clock.now();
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
        authority: hash(&sealed),
        clock,
        deadline,
        slot,
    };
    let result = if manual {
        let row = host.db.active()?.context("NO_ACTIVE_JOB")?;
        host.execute(&row, true)
    } else {
        host.process()
    };
    let finished = clock.now();
    if finished >= deadline || finished < now {
        host.db.stop(finished, "SLOT_EXPIRED")?;
    }
    let report = match result {
        Ok(v) => v,
        Err(error) => {
            let reason = error.to_string();
            if host.db.active()?.is_some()
                || matches!(
                    reason.as_str(),
                    "BASE_MISMATCH" | "SLOT_EXPIRED" | "SELECTION_DIGEST" | "PENDING_RESULT"
                )
            {
                host.db.stop(finished, &reason)?;
            }
            json!({"decision":"HELD","reason":reason})
        }
    };
    let next = (finished + host.grant.settings.interval_seconds).min(
        report["wake"]
            .as_u64()
            .unwrap_or(u64::MAX)
            .max(finished + 1),
    );
    host.db.finish(slot, finished, next, &report)?;
    host.db.summary()
}

pub fn status(dir: &Path) -> Result<Value> {
    Store::open(dir)?.summary()
}

pub fn stop(dir: &Path) -> Result<Value> {
    let db = Store::open(dir)?;
    db.stop(Clock::System.now(), "REVOKED")?;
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
