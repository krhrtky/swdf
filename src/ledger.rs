use crate::{call, canonical_json, digest};
use anyhow::{Context, Result, ensure};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub struct Ledger {
    pub db: Connection,
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(10))?;
        db.execute_batch(
            "
          PRAGMA journal_mode=WAL;
          PRAGMA synchronous=FULL;
          CREATE TABLE IF NOT EXISTS jobs(
            id TEXT PRIMARY KEY, version INTEGER NOT NULL, owner INTEGER NOT NULL,
            active TEXT UNIQUE, body TEXT NOT NULL
          ) STRICT;
          CREATE TABLE IF NOT EXISTS audit(
            ref TEXT PRIMARY KEY, job TEXT NOT NULL, version INTEGER NOT NULL,
            body TEXT NOT NULL, UNIQUE(job,version)
          ) STRICT;
          CREATE TABLE IF NOT EXISTS records(
            kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL, PRIMARY KEY(kind,id)
          ) STRICT;
          CREATE TABLE IF NOT EXISTS events(
            seq INTEGER PRIMARY KEY, kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL
          ) STRICT;
          CREATE INDEX IF NOT EXISTS event_history ON events(kind,id,seq);",
        )?;
        for table in ["audit", "records", "events"] {
            for op in ["UPDATE", "DELETE"] {
                db.execute_batch(&format!(
                    "CREATE TRIGGER IF NOT EXISTS immutable_{table}_{op}
                    BEFORE {op} ON {table} BEGIN SELECT RAISE(ABORT, 'APPEND_ONLY'); END;"
                ))?;
            }
        }
        Ok(Self { db })
    }

    pub fn read_only(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(10))?;
        Ok(Self { db })
    }

    #[cfg(feature = "typescript")]
    pub(crate) fn snapshot<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        ensure!(self.db.is_readonly("main")?, "READ_ONLY");
        let tx = self.db.unchecked_transaction()?;
        let value = f()?;
        tx.commit()?;
        Ok(value)
    }

    pub fn atomic<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        if !self.db.is_autocommit() {
            return f();
        }
        let tx = Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let value = f()?;
        tx.commit()?;
        Ok(value)
    }

    fn one(&self, sql: &str, args: &[&str]) -> Result<Value> {
        let item: Option<String> = self
            .db
            .query_row(sql, rusqlite::params_from_iter(args), |r| r.get(0))
            .optional()?;
        Ok(item
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default())
    }

    fn rows(&self, sql: &str, args: &[&str]) -> Result<Value> {
        let mut stmt = self.db.prepare(sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(args), |row| {
            row.get::<_, String>(0)
        })?;
        Ok(Value::Array(
            rows.map(|row| Ok(serde_json::from_str(&row?)?))
                .collect::<Result<_>>()?,
        ))
    }

    pub fn get(&self, kind: &str, id: &str) -> Result<Value> {
        self.one(
            "SELECT body FROM records WHERE kind=? AND id=?",
            &[kind, id],
        )
    }
    pub fn put(&self, kind: &str, id: &str, data: &Value) -> Result<()> {
        ensure!(!data.is_null(), "RECORD");
        self.db.execute(
            "INSERT INTO records VALUES(?,?,?)",
            params![kind, id, canonical_json(data)],
        )?;
        Ok(())
    }
    pub fn append(&self, kind: &str, id: &str, data: &Value) -> Result<()> {
        self.db.execute(
            "INSERT INTO events(kind,id,body) VALUES(?,?,?)",
            params![kind, id, canonical_json(data)],
        )?;
        Ok(())
    }
    pub fn history(&self, kind: &str, id: &str) -> Result<Value> {
        self.rows(
            "SELECT body FROM events WHERE kind=? AND id=? ORDER BY seq",
            &[kind, id],
        )
    }
    pub fn last(&self, kind: &str, id: &str) -> Result<Value> {
        self.one(
            "SELECT body FROM events WHERE kind=? AND id=? ORDER BY seq DESC LIMIT 1",
            &[kind, id],
        )
    }
    pub fn load(&self, id: &str) -> Result<Value> {
        self.one("SELECT body FROM jobs WHERE id=?", &[id])
    }
    pub fn active(&self, scope: &str) -> Result<Value> {
        self.one("SELECT body FROM jobs WHERE active=?", &[scope])
    }
    pub(crate) fn individual_queue(&self, scope: &str) -> Result<Value> {
        self.rows(
            "SELECT e.body FROM events e LEFT JOIN jobs j ON j.id=json_extract(e.body,'$.key')
             WHERE e.kind='individualQueue' AND e.id=? AND j.id IS NULL ORDER BY e.seq",
            &[scope],
        )
    }

    pub(crate) fn individual_waiting(&self, scope: &str) -> Result<bool> {
        Ok(self.individual_queue(scope)? != json!([]))
    }

    pub fn trace(&self, id: &str) -> Result<Value> {
        self.rows("SELECT body FROM audit WHERE job=? ORDER BY version", &[id])
    }
    pub fn audit(&self, reference: &str) -> Result<Value> {
        let row = self.one("SELECT body FROM audit WHERE ref=?", &[reference])?;
        ensure!(!row.is_null() && digest(&row) == reference, "AUDIT");
        Ok(row)
    }
    pub fn current(&self, job: &Value) -> Result<bool> {
        Ok(self.load(job["id"].as_str().context("STATE")?)? == *job)
    }

    pub fn save(
        &self,
        old: &Value,
        patch: Value,
        event: &str,
        at: u64,
        evidence: Value,
    ) -> Result<Value> {
        ensure!(!self.db.is_autocommit(), "TRANSACTION_REQUIRED");
        let mut job = if old.is_null() {
            json!({})
        } else {
            old.clone()
        };
        job.as_object_mut()
            .context("STATE")?
            .extend(patch.as_object().context("STATE")?.clone());
        let version = old["version"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .context("STATE")?;
        job["version"] = json!(version);
        let active = call(
            "workflow.transition",
            &[old.clone(), job.clone(), evidence.clone()],
        )?;
        let mut row = job.clone();
        row.as_object_mut().context("STATE")?.remove("auditRef");
        row["from"] = old["phase"].clone();
        row["previous"] = old["auditRef"].clone();
        row["at"] = json!(at);
        row["event"] = json!(event);
        row["evidence"] = evidence;
        if job["phase"] != "MERGED" {
            row["nextAction"] = crate::readiness::outcome::advice(&job);
        }
        let reference = digest(&row);
        job["auditRef"] = json!(reference);
        let id = job["id"].as_str().context("STATE")?;
        let owner = job["owner"].as_u64().context("STATE")?;
        let body = canonical_json(&job);
        if old.is_null() {
            self.db.execute(
                "INSERT INTO jobs VALUES(?,?,?,?,?)",
                params![id, version, owner, active.as_str(), body],
            )?;
        } else {
            ensure!(self.current(old)?, "STALE_WORKER");
            let changed=self.db.execute(
                "UPDATE jobs SET version=?,owner=?,active=?,body=? WHERE id=? AND version=? AND owner=?",
                params![version,owner,active.as_str(),body,id,old["version"].as_u64(),old["owner"].as_u64()])?;
            ensure!(changed == 1, "STALE_WORKER");
        }
        self.db.execute(
            "INSERT INTO audit VALUES(?,?,?,?)",
            params![reference, id, version, canonical_json(&row)],
        )?;
        Ok(job)
    }
}
