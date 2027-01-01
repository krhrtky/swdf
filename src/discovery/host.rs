use super::{Draft, Policy, hash, parse, proposals, source};
use crate::assessment::selection::rank;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use rustix::fs::{FlockOperation, flock};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub(super) fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

struct PatrolLock(File);

impl Drop for PatrolLock {
    fn drop(&mut self) {
        // 並行起動した子プロセスに一時的に複製された記述子の close を待たない。
        let _ = flock(&self.0, FlockOperation::Unlock);
    }
}

struct Host {
    db: Connection,
    policy: Policy,
    digest: String,
    source_root: PathBuf,
    _lock: PatrolLock,
}

struct Slot {
    id: u64,
    started: u64,
    deadline: u64,
    scheduled: bool,
}

fn last(db: &Connection) -> Result<Option<Value>> {
    let raw: Option<Vec<u8>> = db
        .query_row(
            "SELECT result FROM runs ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|bytes| parse(&bytes)).transpose()
}

fn health(report: &Value, time: u64) -> Option<&'static str> {
    if report["status"] == "SUSPENDED" {
        return Some("SUSPENDED");
    }
    if report["finishedAt"]
        .as_u64()
        .or(report["startedAt"].as_u64())
        .is_none_or(|at| time < at)
    {
        return Some("CLOCK_ROLLBACK");
    }
    if report["status"] == "RUNNING"
        && report["deadline"]
            .as_u64()
            .is_none_or(|deadline| time >= deadline)
    {
        return Some("POLL_TIMEOUT");
    }
    if report["startBefore"].as_u64().is_some_and(|at| time >= at) {
        return Some("MISSED_POLL");
    }
    None
}

fn suspended(report: &Value, reason: &str) -> Value {
    json!({"status":"SUSPENDED","reason":reason,"run":report["run"],"startedAt":report["startedAt"],
           "nextAt":null,"selection":null})
}

fn policy_digest(raw: &Value, source_root: &Path) -> String {
    if source_root.as_os_str().is_empty() {
        return hash(raw);
    }
    hash(&json!([raw, source_root.as_os_str().as_encoded_bytes()]))
}

impl Host {
    fn open(dir: &Path, config: &Path) -> Result<Self> {
        let (policy, raw) = Policy::read(config)?;
        let source_root = if policy.sources.iter().any(super::Source::relative_file) {
            config
                .canonicalize()?
                .parent()
                .context("CONFIG_PATH")?
                .to_owned()
        } else {
            PathBuf::new()
        };
        let digest = policy_digest(&raw, &source_root);
        fs::create_dir_all(dir)?;
        let lock = dir.join("patrol.lock");
        let file = dir.join("patrol.db");
        ensure!(
            !dir.is_symlink()
                && !lock.is_symlink()
                && !file.is_symlink()
                && (dir.read_dir()?.next().is_none() || lock.is_file()),
            "NOT_PATROL_DIRECTORY"
        );
        let fresh = !lock.exists();
        let owner = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(fresh)
            .truncate(false)
            .open(&lock)?;
        flock(&owner, FlockOperation::NonBlockingLockExclusive).context("PATROL_BUSY")?;
        let lock = PatrolLock(owner);
        let mut db = if fresh {
            ensure!(!file.exists(), "UNEXPECTED_LEDGER");
            Connection::open(file)?
        } else {
            Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_WRITE)
                .context("MISSING_PATROL_DB")?
        };
        let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        ensure!(mode == "wal", "WAL");
        db.execute_batch("PRAGMA synchronous=FULL;")?;
        if fresh {
            let tx = db.transaction()?;
            tx.execute_batch("CREATE TABLE config(digest TEXT PRIMARY KEY, raw BLOB NOT NULL);
             CREATE TABLE runs(id INTEGER PRIMARY KEY, result BLOB NOT NULL);
             CREATE TABLE cursor(source TEXT PRIMARY KEY, through INTEGER NOT NULL, digest TEXT NOT NULL);
             CREATE TABLE records(source TEXT, id TEXT, revision INTEGER, received INTEGER NOT NULL,
               digest TEXT NOT NULL, raw BLOB NOT NULL, PRIMARY KEY(source,id,revision));
             CREATE TABLE proposals(id TEXT, version INTEGER, digest TEXT NOT NULL, run INTEGER NOT NULL,
               raw BLOB NOT NULL, PRIMARY KEY(id,version));")?;
            tx.execute(
                "INSERT INTO config VALUES(?,?)",
                params![digest, serde_json::to_vec(&raw)?],
            )?;
            tx.commit()?;
        }
        let (saved_digest, saved): (String, Vec<u8>) = db
            .query_row(
                "SELECT digest,raw FROM config WHERE digest IN (?,?)",
                params![digest, hash(&raw)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .context("POLICY_CHANGED")?;
        ensure!(parse(&saved)? == raw, "POLICY_CHANGED");
        ensure!(
            saved_digest == digest,
            "UNBOUND_SOURCE_ROOT 旧台帳は相対パスの取得元を確認できません。既存の DIR は保持し、新しい DIR を指定してください"
        );
        Ok(Self {
            db,
            policy,
            digest,
            source_root,
            _lock: lock,
        })
    }

    fn start(&self, scheduled: bool) -> Result<Result<Slot, Value>> {
        let time = now()?;
        let mut id = 1;
        let mut scheduled = scheduled;
        if let Some(report) = last(&self.db)? {
            let previous = report["run"].as_u64().context("CORRUPT_RUN")?;
            if let Some(reason) = health(&report, time) {
                if report["status"] == "SUSPENDED" {
                    return Ok(Err(report));
                }
                let mut stop = suspended(&report, reason);
                stop["run"] = json!(previous + 1);
                stop["previousRun"] = json!(previous);
                self.db.execute(
                    "INSERT INTO runs VALUES(?,?)",
                    params![previous + 1, serde_json::to_vec(&stop)?],
                )?;
                return Ok(Err(stop));
            }
            if report["status"] == "RUNNING" {
                return Ok(Ok(Slot {
                    id: previous,
                    started: report["startedAt"].as_u64().context("CORRUPT_RUN")?,
                    deadline: report["deadline"].as_u64().context("CORRUPT_RUN")?,
                    scheduled: scheduled || report["scheduled"] == true,
                }));
            }
            scheduled |= report["scheduled"] == true;
            id = previous + 1;
        }
        let deadline = time + self.policy.timeout_seconds;
        let report = json!({"status":"RUNNING","run":id,"startedAt":time,"deadline":deadline,
                          "scheduled":scheduled,"selection":null});
        self.db.execute(
            "INSERT INTO runs VALUES(?,?)",
            params![id, serde_json::to_vec(&report)?],
        )?;
        Ok(Ok(Slot {
            id,
            started: time,
            deadline,
            scheduled,
        }))
    }

    fn poll(&mut self, config: &Path, scheduled: bool) -> Result<Value> {
        let slot = match self.start(scheduled)? {
            Ok(slot) => slot,
            Err(report) => return Ok(report),
        };
        let policy = &self.policy;
        let result = (|| -> Result<Value> {
            ensure!(
                policy_digest(&parse(&source::file(config)?)?, &self.source_root) == self.digest,
                "POLICY_CHANGED"
            );
            let mut batches = Vec::new();
            for s in &policy.sources {
                ensure!(now()? < slot.deadline, "POLL_TIMEOUT");
                let batch = source::read(
                    s,
                    &self.source_root,
                    &self.db,
                    slot.deadline,
                    policy.max_age_seconds,
                )
                .with_context(|| format!("SOURCE {}", s.id))?;
                batches.push(batch);
            }
            batches.sort_by(|a, b| a.id.cmp(&b.id));
            let tx = self.db.transaction()?;
            let mut counts = Vec::new();
            let mut rows = Vec::new();
            for batch in &batches {
                counts.push(ingest(&tx, batch)?);
                rows.extend(
                    batch
                        .records
                        .values()
                        .map(|record| (batch.id.as_str(), record)),
                );
            }
            let (drafts, unknown) = proposals(policy, &rows)?;
            let mut candidates = Vec::new();
            let mut details = Vec::new();
            for mut draft in drafts {
                details.push(save_proposal(&tx, &mut draft, slot.id)?);
                candidates.push(draft.candidate);
            }
            let ranking = rank(&candidates).context("INVALID_RANKING")?;
            let mut result = json!({"status":"READY","sources":counts,"candidates":details,
                "unmapped":unknown,"selection":ranking,"target":policy.target,"base":policy.base,
                "policyDigest":self.digest,"mode":"REVIEW_ONLY"});
            ensure!(
                policy_digest(&parse(&source::file(config)?)?, &self.source_root) == self.digest,
                "POLICY_CHANGED"
            );
            let time = now()?;
            ensure!(
                batches
                    .iter()
                    .all(|b| time >= b.through && time - b.through < policy.max_age_seconds),
                "STALE_SOURCE"
            );
            ensure!(time >= slot.started && time < slot.deadline, "POLL_TIMEOUT");
            finish(&tx, policy, &slot, time, &mut result)?;
            tx.commit()?;
            Ok(result)
        })();
        match result {
            Ok(report) => Ok(report),
            Err(error) => {
                let time = now()?;
                let reason = if time < slot.started {
                    "CLOCK_ROLLBACK".to_owned()
                } else if time >= slot.deadline {
                    "POLL_TIMEOUT".to_owned()
                } else {
                    format!("{error:#}")
                };
                let stop =
                    time < slot.started || time >= slot.deadline || reason == "POLICY_CHANGED";
                let mut report = json!({"status":if stop {"SUSPENDED"} else {"HELD"},
                    "reason":reason,"selection":null});
                finish(&self.db, policy, &slot, time, &mut report)?;
                Ok(report)
            }
        }
    }
}

fn finish(
    db: &Connection,
    policy: &Policy,
    slot: &Slot,
    time: u64,
    report: &mut Value,
) -> Result<()> {
    let next = time + policy.interval_seconds;
    report["run"] = json!(slot.id);
    report["startedAt"] = json!(slot.started);
    report["deadline"] = json!(slot.deadline);
    report["finishedAt"] = json!(time);
    report["scheduled"] = json!(slot.scheduled);
    if slot.scheduled && report["status"] != "SUSPENDED" {
        report["nextAt"] = json!(next);
        report["startBefore"] = json!(next + policy.max_delay_seconds);
    }
    let count = db.execute(
        "UPDATE runs SET result=? WHERE id=?",
        params![serde_json::to_vec(report)?, slot.id],
    )?;
    ensure!(count == 1, "MISSING_RUN");
    Ok(())
}

fn ingest(db: &Connection, batch: &source::Batch) -> Result<Value> {
    let digest = hash(&json!(batch.records));
    let old: Option<(u64, String)> = db
        .query_row(
            "SELECT through,digest FROM cursor WHERE source=?",
            [&batch.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((previous, saved)) = old {
        ensure!(batch.through >= previous, "CURSOR_ROLLBACK");
        ensure!(
            previous != batch.through || digest == saved,
            "SNAPSHOT_CONFLICT"
        );
    }
    let mut stmt = db.prepare("SELECT id,max(revision) FROM records WHERE source=? GROUP BY id")?;
    let previous = stmt.query_map([&batch.id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
    })?;
    for row in previous {
        let (id, rev) = row?;
        let current = batch.records.get(&id).context("MISSING_PREVIOUS_RECORD")?;
        ensure!(current.revision >= rev, "REVISION_ROLLBACK");
    }
    let mut added = 0;
    for r in batch.records.values() {
        let raw = json!(r);
        let h = hash(&raw);
        let bytes = serde_json::to_vec(&raw)?;
        let changed = db.execute(
            "INSERT INTO records VALUES(?,?,?,?,?,?) ON CONFLICT(source,id,revision) DO NOTHING",
            params![batch.id, r.id, r.revision, batch.received, h, bytes],
        )?;
        if changed == 0 {
            let matches: bool = db.query_row(
                "SELECT digest=? AND raw=? FROM records WHERE source=? AND id=? AND revision=?",
                params![h, bytes, batch.id, r.id, r.revision],
                |row| row.get(0),
            )?;
            ensure!(matches, "CONTENT_CONFLICT");
        }
        added += changed;
    }
    db.execute("INSERT INTO cursor VALUES(?,?,?) ON CONFLICT(source) DO UPDATE SET through=excluded.through,digest=excluded.digest",
        params![batch.id,batch.through,digest])?;
    Ok(
        json!({"id":batch.id,"through":batch.through,"digest":digest,"unique":batch.records.len(),
        "duplicates":batch.duplicates,"newRevisions":added}),
    )
}

fn save_proposal(db: &Connection, draft: &mut Draft, run: u64) -> Result<Value> {
    let c = &mut draft.candidate;
    let old: Option<(u64, String, Vec<u8>)> = db
        .query_row(
            "SELECT version,digest,raw FROM proposals WHERE id=? ORDER BY version DESC LIMIT 1",
            [&c.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let digest = hash(&draft.detail);
    if let Some((version, h, bytes)) = old {
        let previous = parse(&bytes)?;
        ensure!(hash(&previous["detail"]) == h, "CORRUPT_PROPOSAL");
        c.first_seen = c.first_seen.min(
            previous["candidate"]["first_seen"]
                .as_u64()
                .context("FIRST_SEEN")?,
        );
        if h == digest {
            c.version = version;
            ensure!(previous["candidate"] == json!(c), "CORRUPT_PROPOSAL");
            return Ok(previous);
        }
        c.version = version + 1;
    }
    let data = json!({"candidate":c,"previous":(c.version>1).then_some(c.version-1),
        "detail":draft.detail});
    db.execute(
        "INSERT INTO proposals VALUES(?,?,?,?,?)",
        params![c.id, c.version, digest, run, serde_json::to_vec(&data)?],
    )?;
    Ok(data)
}

pub fn scan(dir: &Path, config: &Path) -> Result<Value> {
    Host::open(dir, config)?.poll(config, false)
}

pub fn status(dir: &Path) -> Result<Value> {
    let path = dir.join("patrol.db");
    ensure!(!dir.is_symlink() && !path.is_symlink(), "INVALID_PATH");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let report = last(&db)?.context("NOT_STARTED")?;
    match health(&report, now()?) {
        Some(reason) if reason != "SUSPENDED" => Ok(suspended(&report, reason)),
        _ => Ok(report),
    }
}

fn emit(value: &Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()?;
    Ok(())
}

pub fn watch(dir: &Path, config: &Path, mut rounds: Option<u64>) -> Result<bool> {
    ensure!(rounds != Some(0), "INVALID_COUNT");
    let mut host = Host::open(dir, config)?;
    loop {
        if let Some(prior) = last(&host.db)? {
            while let Some(next) = prior["nextAt"].as_u64() {
                let time = now()?;
                if health(&prior, time).is_some() || time >= next {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
        }
        let result = host.poll(config, true)?;
        emit(&result)?;
        if result["status"] == "SUSPENDED" || rounds == Some(1) {
            return Ok(result["status"] == "READY");
        }
        rounds = rounds.map(|left| left - 1);
    }
}

pub fn monitor(dir: &Path) -> Result<bool> {
    let mut prior = None;
    loop {
        let report = status(dir)?;
        let event = json!({"run":report["run"],"status":report["status"],"nextAt":report["nextAt"],"reason":report["reason"]});
        if prior.as_ref() != Some(&event) {
            emit(&event)?;
            prior = Some(event);
        }
        if report["status"] == "SUSPENDED" || report["status"] == "HELD" {
            return Ok(false);
        }
        ensure!(report["scheduled"] == true, "NOT_SCHEDULED");
        thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn d13_an_inherited_descriptor_does_not_block_the_next_scan() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let config = Path::new("domain/discovery/discovery.example.json");
        let patrol = Host::open(dir.path(), config)?;
        let inherited = patrol._lock.0.try_clone()?;
        assert_eq!(
            Host::open(dir.path(), config).err().unwrap().to_string(),
            "PATROL_BUSY"
        );
        drop(patrol);
        Host::open(dir.path(), config)?;
        drop(inherited);
        Ok(())
    }
}
