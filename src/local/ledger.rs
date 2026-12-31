use super::git::Commit;
use crate::{assessment::observation, contract};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs::{File, OpenOptions},
    path::Path,
};

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Trial {
    pub input: String,
    pub cost: u64,
    pub launched: bool,
    pub answer: Option<Value>,
    pub candidate: Option<Commit>,
    pub failures: BTreeSet<String>,
    pub evidence: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Operation {
    pub kind: String,
    pub body: String,
    pub claimed_at: u64,
    pub origin: Option<u64>,
    pub polls: Vec<u64>,
    pub confirmed: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    #[default]
    Queued,
    Admitted,
    Build,
    Verify,
    Publishing,
    Published,
    Issued,
    Unknown,
    Incident,
    Held,
    Merged,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Ci {
    pub head: String,
    pub started: u64,
    pub next: u64,
    pub passed: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Job {
    pub phase: Phase,
    pub version: u64,
    pub generation: u64,
    pub accepted_at: Option<u64>,
    pub trials: Vec<Trial>,
    pub receipt: Option<Value>,
    pub operations: Vec<Operation>,
    pub merge: Option<Commit>,
    pub observation: Option<observation::Plan>,
    pub reports: Vec<observation::Report>,
    pub stopped: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ci: Option<Ci>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub probes: Vec<Value>,
}

impl Job {
    pub fn pending(&self) -> Option<&Operation> {
        self.operations.last().filter(|op| !op.confirmed)
    }
    pub fn candidate(&self) -> Result<&Commit> {
        self.trials
            .last()
            .and_then(|t| t.candidate.as_ref())
            .context("MISSING_CANDIDATE")
    }
    pub fn cost(&self) -> u64 {
        self.trials.iter().map(|t| t.cost).sum()
    }
    pub fn outcome(&self, now: u64) -> Option<observation::Outcome> {
        self.observation
            .as_ref()
            .map(|plan| observation::evaluate(plan, &self.reports, now))
    }
}

pub struct Ledger {
    _owner: File,
    db: Connection,
    pub remote: Connection,
    pub vault: Connection,
}

fn connect(file: &Path, new: bool) -> Result<Connection> {
    ensure!(
        !file.is_symlink() && (new && !file.exists() || !new && file.is_file()),
        "STORAGE_INCOMPLETE"
    );
    let flags = if new {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let db = Connection::open_with_flags(file, flags)?;
    let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    ensure!(mode == "wal", "WAL");
    db.execute_batch("PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    Ok(db)
}

impl Ledger {
    pub fn open(dir: &Path) -> Result<(Self, bool)> {
        std::fs::create_dir_all(dir)?;
        ensure!(!dir.is_symlink(), "UNSAFE_DIRECTORY");
        let lock = dir.join("owner.lock");
        ensure!(!lock.is_symlink(), "UNSAFE_LOCK");
        ensure!(
            dir.read_dir()?.next().is_none() || lock.is_file(),
            "NOT_A_FACTORY_DIRECTORY"
        );
        let owner = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock)?;
        flock(&owner, FlockOperation::LockExclusive)?;
        let new = std::fs::read_dir(dir)?
            .collect::<std::io::Result<Vec<_>>>()?
            .len()
            == 1;
        let db = connect(&dir.join("ledger.db"), new)?;
        let remote = connect(&dir.join("github.db"), new)?;
        let vault = connect(&dir.join("evidence.db"), new)?;
        if new {
            db.execute_batch("CREATE TABLE approval(id INTEGER PRIMARY KEY CHECK(id=1), envelope BLOB NOT NULL);
              CREATE TABLE audit(version INTEGER PRIMARY KEY, generation INTEGER NOT NULL, at INTEGER NOT NULL,
                event TEXT NOT NULL, state BLOB NOT NULL);")?;
            remote.execute_batch("CREATE TABLE sends(kind TEXT PRIMARY KEY, body TEXT NOT NULL, result BLOB NOT NULL);")?;
            vault.execute_batch("CREATE TABLE evidence(binding TEXT PRIMARY KEY, digest TEXT NOT NULL, original BLOB NOT NULL);")?;
        }
        Ok((
            Self {
                _owner: owner,
                db,
                remote,
                vault,
            },
            new,
        ))
    }

    pub fn register(&mut self, envelope: &Value, now: u64) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO approval VALUES (1,?)",
            [contract::canonical(envelope)],
        )?;
        tx.execute(
            "INSERT INTO audit VALUES (0,0,?,'QUEUE',?)",
            params![now, serde_json::to_vec(&Job::default())?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn envelope(&self) -> Result<Value> {
        let bytes: Vec<u8> =
            self.db
                .query_row("SELECT envelope FROM approval WHERE id=1", [], |r| r.get(0))?;
        contract::parse(&bytes)
    }

    pub fn last_confirmation(&self) -> Result<u64> {
        Ok(self.db.query_row(
            "SELECT at FROM audit WHERE event='CONFIRM' ORDER BY version DESC LIMIT 1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn last_time(&self) -> Result<u64> {
        Ok(self.db.query_row(
            "SELECT at FROM audit ORDER BY version DESC LIMIT 1",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn load(&self) -> Result<Job> {
        let (version, generation, bytes): (u64, u64, Vec<u8>) = self.db.query_row(
            "SELECT version,generation,state FROM audit ORDER BY version DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let job: Job = serde_json::from_slice(&bytes)?;
        let count: u64 = self
            .db
            .query_row("SELECT count(*) FROM audit", [], |r| r.get(0))?;
        ensure!(
            job.version == version && job.generation == generation && count == version + 1,
            "LEDGER_GAP"
        );
        Ok(job)
    }

    pub fn record(&self, job: &mut Job, now: u64, event: &str) -> Result<()> {
        let version = job.version;
        let generation = job.generation;
        job.version = version.checked_add(1).context("VERSION")?;
        if event == "TAKEOVER" {
            job.generation = generation.checked_add(1).context("GENERATION")?;
        }
        let changed=self.db.execute(
            "INSERT INTO audit(version,generation,at,event,state)
             SELECT ?1,?2,?3,?4,?5 FROM audit
             WHERE version=?6 AND generation=?7 AND at<=?3 AND version=(SELECT max(version) FROM audit)",
             params![job.version,job.generation,now,event,serde_json::to_vec(job)?,version,generation])?;
        ensure!(changed == 1, "STALE_OWNER_OR_CLOCK");
        Ok(())
    }

    pub fn archive(&self, binding: &str, original: &Value) -> Result<String> {
        let digest = contract::hash(original);
        self.vault.execute(
            "INSERT INTO evidence VALUES (?,?,?) ON CONFLICT(binding) DO NOTHING",
            params![binding, digest, contract::canonical(original)],
        )?;
        self.evidence(binding, &digest)?;
        Ok(digest)
    }
    pub fn evidence(&self, binding: &str, digest: &str) -> Result<Value> {
        let bytes: Vec<u8> = self.vault.query_row(
            "SELECT original FROM evidence WHERE binding=? AND digest=?",
            params![binding, digest],
            |r| r.get(0),
        )?;
        let original = contract::parse(&bytes)?;
        ensure!(contract::hash(&original) == digest, "EVIDENCE_MISMATCH");
        Ok(original)
    }

    pub fn send(&self, op: &Operation, result: &Value) -> Result<()> {
        self.remote.execute(
            "INSERT INTO sends VALUES (?,?,?)",
            params![op.kind, op.body, contract::canonical(result)],
        )?;
        Ok(())
    }
    pub fn query(&self, op: &Operation) -> Result<Option<Value>> {
        let row: Option<(String, Vec<u8>)> = self
            .remote
            .query_row(
                "SELECT body,result FROM sends WHERE kind=?",
                [&op.kind],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((body, bytes)) if body == op.body => Ok(Some(contract::parse(&bytes)?)),
            Some(_) => Ok(Some(json!({"conflict":true}))),
        }
    }

    pub fn summary(&self, job: &Job, now: u64) -> Result<Value> {
        let mut stmt = self
            .remote
            .prepare("SELECT kind FROM sends ORDER BY rowid")?;
        let sent = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let data = &self.envelope()?["data"];
        Ok(
            json!({"mode":data["mode"],"workId":data["order"]["workId"],"base":data["order"]["base"],
            "orderDigest":data["plan"]["orderDigest"],"policyDigest":data["plan"]["policyDigest"],
            "phase":job.phase,"reason":job.stopped,"auditRef":job.version,"generation":job.generation,
            "reserved":job.cost(),"trials":job.trials.iter().map(|t|json!({
                "launched":t.launched,"candidate":t.candidate,"failures":t.failures.len(),"inputDigest":t.input,
                "evidence":t.evidence})).collect::<Vec<_>>(),
            "receipt":job.receipt.as_ref().map(|e|&e["data"]),"operations":job.operations,
            "mockSends":sent,"merge":job.merge,"outcome":job.outcome(now)}),
        )
    }
}
