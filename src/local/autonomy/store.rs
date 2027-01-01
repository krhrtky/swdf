use super::*;
use crate::contract::{canonical, parse};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};

pub(super) struct Store(pub Connection, PathBuf);
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct Assignment {
    pub number: u64,
    pub id: String,
    pub work: String,
    pub base: String,
    pub selection: String,
    pub at: u64,
    pub impact: u64,
    pub version: u64,
}

fn connection(root: &Path, new: bool) -> Result<Connection> {
    let path = root.join("factory.db");
    ensure!(
        !root.is_symlink()
            && !path.is_symlink()
            && (if new { !path.exists() } else { path.is_file() }),
        "MISSING_FACTORY"
    );
    let flags = if new {
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let db = Connection::open_with_flags(path, flags)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;")?;
    Ok(db)
}
fn decode(raw: Vec<u8>) -> Result<Value> {
    parse(&raw)
}

fn issue_states(
    settings: &Value,
    scan: &Value,
    orders: &[Value],
    publications: &Value,
    stopped: bool,
) -> Result<BTreeMap<String, Value>> {
    let mut states = BTreeMap::new();
    for entry in settings["profiles"]
        .as_array()
        .context("MISSING_PROFILES")?
    {
        let id = entry["rule"]["id"].as_str().context("MISSING_PROFILE")?;
        let issue = &scan["issues"][id];
        let number = entry["issue"]["number"]
            .as_u64()
            .or_else(|| issue["number"].as_u64())
            .or_else(|| {
                publications.as_array()?.iter().find_map(|post| {
                    if post["kind"] == "CREATE" && post["profile"] == id {
                        post["remoteId"].as_u64()
                    } else {
                        None
                    }
                })
            });
        let Some(number) = number else {
            continue;
        };
        let active = orders
            .iter()
            .find(|order| order["id"] == id)
            .and_then(|order| order["active"].as_bool());
        let wait = &scan["issueWaits"][id];
        let next = wait["nextCheckAt"].as_u64();
        let (state, next_check_at) = match active {
            Some(false) => ("COMPLETED", None),
            _ if stopped => ("SUSPENDED", None),
            Some(true) => ("IN_PROGRESS", None),
            None if issue.is_null() => ("UNREAD", None),
            None if issue["state"] == "CLOSED"
                || issue["assignees"].as_u64().is_some_and(|n| n > 0) =>
            {
                ("WAITING_FOR_UPDATE", next)
            }
            None if scan["sourceChecks"][id].is_string() => ("WAITING_FOR_SOURCE", next),
            None if wait.is_object() => {
                let blocked = issue["blockedBy"].as_u64().is_some_and(|n| n > 0)
                    || issue["readiness"]["reasons"]
                        .as_array()
                        .is_some_and(|reasons| {
                            reasons.iter().any(|reason| reason == "DECLARED_DEPENDENCY")
                        });
                if blocked {
                    ("WAITING_FOR_DEPENDENCIES", next)
                } else {
                    ("WAITING_FOR_UPDATE", next)
                }
            }
            None => ("READY", None),
        };
        let status = json!({"profile":id,"state":state,"nextCheckAt":next_check_at});
        ensure!(
            states.insert(number.to_string(), status).is_none(),
            "DUPLICATE_GITHUB_ISSUE"
        );
    }
    Ok(states)
}

impl Store {
    pub fn create(dir: &Path, envelope: &Value, now: u64) -> Result<Self> {
        let db = connection(dir, true)?;
        db.execute_batch("CREATE TABLE scope(id INTEGER PRIMARY KEY CHECK(id=1), grant_doc BLOB NOT NULL, next INTEGER NOT NULL);
            CREATE TABLE stops(reason TEXT PRIMARY KEY, at INTEGER NOT NULL);
            CREATE TABLE slots(seq INTEGER PRIMARY KEY, scheduled INTEGER NOT NULL, started INTEGER NOT NULL, deadline INTEGER NOT NULL, finished INTEGER, report BLOB);
            CREATE TABLE scans(seq INTEGER PRIMARY KEY REFERENCES slots, digest TEXT NOT NULL, evidence BLOB NOT NULL, duplicates INTEGER NOT NULL);
            CREATE TABLE orders(number INTEGER PRIMARY KEY, seq INTEGER UNIQUE REFERENCES scans, id TEXT NOT NULL UNIQUE, work TEXT NOT NULL UNIQUE,
                assignment BLOB NOT NULL, reservation INTEGER NOT NULL, spent INTEGER NOT NULL DEFAULT 0,
                job BLOB, admitted INTEGER NOT NULL DEFAULT 0,approval TEXT,active INTEGER NOT NULL DEFAULT 1 CHECK(active IN (0,1)));
            CREATE TABLE issue_checks(number INTEGER PRIMARY KEY REFERENCES orders(number), result BLOB NOT NULL);
            CREATE TABLE publications(key TEXT PRIMARY KEY, profile TEXT NOT NULL, kind TEXT NOT NULL,
                repository TEXT NOT NULL, repository_id TEXT NOT NULL, remote INTEGER);
            CREATE UNIQUE INDEX one_active ON orders(active) WHERE active=1;")?;
        db.execute(
            "INSERT INTO scope VALUES(1,?,?)",
            params![canonical(envelope), now],
        )?;
        Ok(Self(db, dir.into()))
    }
    pub fn open(dir: &Path) -> Result<Self> {
        Ok(Self(connection(dir, false)?, dir.into()))
    }
    pub fn sealed(&self) -> Result<Value> {
        decode(
            self.0
                .query_row("SELECT grant_doc FROM scope WHERE id=1", [], |r| r.get(0))?,
        )
    }
    pub fn stop(&self, at: u64, reason: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO stops VALUES(?,?)",
            params![reason, at],
        )?;
        Ok(())
    }
    pub fn recheck_issue(
        &self,
        row: &Assignment,
        selection: &Value,
        fetched: Result<CheckedIssue>,
        at: u64,
    ) -> Result<CheckedIssue> {
        let observed = json!(fetched.as_ref().ok());
        let result = fetched.and_then(|issue| {
            issue.verify_selection(&selection["issues"][&row.id])?;
            Ok(issue)
        });
        let reason = result.as_ref().err().map(ToString::to_string);
        let check = json!({"at":at,"id":row.id,"issue":observed,"reason":reason});
        let tx = self.0.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO issue_checks VALUES(?,?) ON CONFLICT(number) DO UPDATE SET result=excluded.result",
            params![row.number, canonical(&check)],
        )?;
        if let Some(reason) = reason {
            self.stop(at, &reason)?;
        }
        tx.commit()?;
        result
    }
    pub fn record_signals(
        &self,
        sim: &Simulation,
        now: u64,
        confirmed_key: Option<&str>,
    ) -> Result<()> {
        if let Some(key) = &sim.late_miss {
            if confirmed_key == Some(key.as_str())
                || self
                    .orders()?
                    .iter()
                    .any(|order| order["key"] == *key && order["job"]["phase"] == "MERGED")
            {
                self.stop(now, "CONFIRMED_MISS")?;
            }
        }
        if sim.failed_qualification {
            self.stop(now, "QUALIFICATION_FAILED")?;
        }
        Ok(())
    }
    pub fn check_signals(&self, sim: &Simulation, now: u64) -> Result<()> {
        self.record_signals(sim, now, None)?;
        if let Some(reason) = self.reason()? {
            bail!("{reason}");
        }
        Ok(())
    }
    pub fn reason(&self) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT reason FROM stops ORDER BY rowid LIMIT 1", [], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn allowed(&self, authority: &str, at: u64) -> Result<()> {
        if let Some(reason) = self.reason()? {
            bail!("{reason}");
        }
        self.verify_authority(authority, at)
    }
    pub(super) fn recheck_source(&self, evidence: &Value) -> Result<delegated::Snapshot> {
        delegated::Snapshot::recheck(
            &read_json(&self.1.join("monitor.json"))?,
            &evidence["source"],
        )
    }
    pub fn while_active(
        &self,
        permit: &Permit,
        since: u64,
        write: impl FnOnce(u64) -> Result<()>,
    ) -> Result<u64> {
        // 案件台帳だけの排他では、委任の取消しと送信権の消費が競合する。
        let tx = Transaction::new_unchecked(&self.0, TransactionBehavior::Immediate)?;
        let at = permit.write_time(self, since)?;
        write(at)?;
        tx.commit()?;
        Ok(at)
    }
    pub fn verify_authority(&self, authority: &str, at: u64) -> Result<()> {
        let grant = self.sealed()?;
        ensure!(
            hash(&grant) == authority
                && read_json(&self.1.join("delegation.json")).context("DELEGATION_CHANGED")?
                    == grant,
            "DELEGATION_CHANGED"
        );
        ensure!(
            grant["data"]["issued"].as_u64().is_some_and(|t| at >= t)
                && grant["data"]["expires"].as_u64().is_some_and(|t| at < t),
            "DELEGATION_EXPIRED"
        );
        Ok(())
    }
    pub fn due(&self) -> Result<u64> {
        Ok(self
            .0
            .query_row("SELECT next FROM scope", [], |r| r.get(0))?)
    }
    pub fn watchdog(&self, at: u64, grace: u64) -> Result<()> {
        let latest = self
            .0
            .query_row(
                "SELECT started,deadline,finished FROM slots ORDER BY seq DESC LIMIT 1",
                [],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, u64>(1)?,
                        r.get::<_, Option<u64>>(2)?,
                    ))
                },
            )
            .optional()?;
        if let Some((start, end, finished)) = latest {
            if at < finished.unwrap_or(start) {
                self.stop(at, "CLOCK_ROLLBACK")?;
            }
            if finished.is_none() {
                if at >= end {
                    self.stop(at, "SLOT_EXPIRED")?;
                }
                return Ok(());
            }
        }
        if at >= self.due()?.saturating_add(grace) {
            self.stop(at, "MISSED_SLOT")?;
        }
        Ok(())
    }
    pub fn start(&self, at: u64, policy: &Settings) -> Result<(u64, u64)> {
        self.watchdog(at, policy.max_delay_seconds)?;
        if let Some(slot) = self
            .0
            .query_row(
                "SELECT seq,deadline FROM slots WHERE finished IS NULL",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        {
            return Ok(slot);
        }
        let deadline = at + policy.timeout_seconds;
        self.0.execute(
            "INSERT INTO slots(scheduled,started,deadline) VALUES(?,?,?)",
            params![self.due()?, at, deadline],
        )?;
        Ok((self.0.last_insert_rowid() as u64, deadline))
    }
    pub fn finish(&self, seq: u64, at: u64, next: u64, report: &Value) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        let mut report = report.clone();
        if let Some(settlement) = report
            .as_object_mut()
            .context("BAD_REPORT")?
            .remove("settlement")
        {
            let row = serde_json::from_value(settlement["assignment"].clone())?;
            self.settle(
                &row,
                &settlement["job"],
                settlement["spent"].as_u64().context("MISSING_COST")?,
                settlement["done"] == true,
            )?;
        }
        ensure!(
            tx.execute(
                "UPDATE slots SET finished=?,report=? WHERE seq=? AND finished IS NULL",
                params![at, canonical(&report), seq]
            )? == 1,
            "STALE_SLOT"
        );
        tx.execute("UPDATE scope SET next=?", [next])?;
        tx.commit()?;
        Ok(())
    }
    pub fn assignments(&self) -> Result<Vec<Assignment>> {
        let mut stmt = self
            .0
            .prepare("SELECT assignment FROM orders WHERE active=0 ORDER BY number")?;
        let rows = stmt.query_map([], |r| r.get::<_, Vec<u8>>(0))?;
        rows.map(|raw| Ok(serde_json::from_value(decode(raw?)?)?))
            .collect()
    }
    pub fn pending_report(&self, seq: u64) -> Result<Option<Value>> {
        self.0
            .query_row(
                "SELECT report FROM slots WHERE seq=? AND finished IS NULL",
                [seq],
                |r| r.get::<_, Option<Vec<u8>>>(0),
            )?
            .map(decode)
            .transpose()
    }
    pub fn resume_scan(&self, seq: u64) -> Result<Option<Value>> {
        let Some((digest, bytes, duplicates)) = self
            .0
            .query_row(
                "SELECT digest,evidence,duplicates FROM scans WHERE seq=?",
                [seq],
                |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, usize>(2)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let scan = Self::checked_scan(digest, bytes)?;
        ensure!(
            scan["decision"] == "HELD" || scan["decision"] == "IDLE",
            "ORPHAN_SELECTION"
        );
        if let Some(report) = self.pending_report(seq)? {
            ensure!(
                report["decision"] == scan["decision"] && report.get("settlement").is_none(),
                "BAD_REPORT"
            );
            return Ok(Some(report));
        }
        // 旧台帳では HELD に至った理由を保存していないため、予算不足とは断定できない。
        Ok(Some(if scan["decision"] == "HELD" {
            json!({"decision":"HELD","reason":"SCAN_REASON_UNAVAILABLE","duplicates":duplicates})
        } else {
            json!({"decision":"IDLE","duplicates":duplicates})
        }))
    }
    pub fn active(&self) -> Result<Option<Assignment>> {
        let raw: Option<Vec<u8>> = self
            .0
            .query_row("SELECT assignment FROM orders WHERE active=1", [], |r| {
                r.get(0)
            })
            .optional()?;
        raw.map(|bytes| Ok(serde_json::from_value(decode(bytes)?)?))
            .transpose()
    }
    pub fn usage(&self) -> Result<(u64, u64, u64)> {
        Ok(self.0.query_row(
            "SELECT count(*),coalesce(sum(reservation),0),coalesce(sum(spent),0) FROM orders",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }
    pub fn orders(&self) -> Result<Vec<Value>> {
        let mut stmt = self
            .0
            .prepare("SELECT assignment,job,active FROM orders ORDER BY number")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let a: Assignment = serde_json::from_value(decode(r.get(0)?)?)?;
            let job = r.get::<_, Option<Vec<u8>>>(1)?.map(decode).transpose()?;
            let repo = self.sealed()?["data"]["settings"]["repo"].clone();
            out.push(json!({"number":a.number,"key":format!("{repo}/{}",a.work),"id":a.id,"version":a.version,
                "active":r.get::<_,bool>(2)?,"selection":a.selection,"impact":a.impact,"job":job}));
        }
        Ok(out)
    }
    pub fn scan(&self, number: Option<u64>) -> Result<Value> {
        let sql = if number.is_some() {
            "SELECT digest,evidence FROM scans JOIN orders USING(seq) WHERE number=?1"
        } else {
            "SELECT digest,evidence FROM scans WHERE ?1 IS NULL ORDER BY seq DESC LIMIT 1"
        };
        let Some((digest, bytes)) = self
            .0
            .query_row(sql, [number], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .optional()?
        else {
            ensure!(number.is_none(), "NO_SELECTION");
            return Ok(Value::Null);
        };
        Self::checked_scan(digest, bytes)
    }
    fn checked_scan(digest: String, bytes: Vec<u8>) -> Result<Value> {
        let value = decode(bytes)?;
        ensure!(hash(&value) == digest, "SELECTION_DIGEST");
        Ok(value)
    }
    pub fn record_scan(
        host: &Host<'_>,
        evidence: &Value,
        duplicates: usize,
        row: Option<&Assignment>,
        report: Option<&Value>,
    ) -> Result<()> {
        let db = &host.db;
        let seq = host.slot;
        let settings = &host.grant.settings;
        let digest = hash(evidence);
        let before = host.clock.now();
        let tx = Transaction::new_unchecked(&db.0, TransactionBehavior::Immediate)?;
        // Issue の取得中や書込の待機中に届いた失効は、予約を作らず停止だけを確定する。
        let signals =
            simulation(host.dir).and_then(|sim| db.record_signals(&sim, host.clock.now(), None));
        let source = db.recheck_source(evidence);
        let at = host.clock.now();
        if let Err(error) = signals.and_then(|()| {
            ensure!(at >= before, "CLOCK_ROLLBACK");
            host.allowed_at(at)
        }) {
            db.stop(at, &error.to_string())?;
            tx.commit()?;
            return Err(error);
        }
        source?.check_age(at, settings.max_age_seconds)?;
        tx.execute(
            "INSERT INTO scans VALUES(?,?,?,?)",
            params![seq, digest, canonical(evidence), duplicates],
        )?;
        if let Some(report) = report {
            ensure!(
                tx.execute(
                    "UPDATE slots SET report=? WHERE seq=? AND finished IS NULL AND report IS NULL",
                    params![canonical(report), seq],
                )? == 1,
                "STALE_SLOT"
            );
        }
        if let Some(a) = row {
            let (count, reserved, _) = db.usage()?;
            ensure!(
                count + 1 == a.number
                    && count < settings.max_orders
                    && reserved + BUDGET <= settings.budget
                    && a.selection == digest,
                "RESERVATION"
            );
            tx.execute(
                "INSERT INTO orders(number,seq,id,work,assignment,reservation) VALUES(?,?,?,?,?,?)",
                params![a.number, seq, a.id, a.work, canonical(&json!(a)), BUDGET],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    fn settle(&self, row: &Assignment, job: &Value, spent: u64, done: bool) -> Result<()> {
        ensure!(self.0.execute("UPDATE orders SET job=?,spent=?,active=? WHERE number=? AND active=1 AND spent<=? AND reservation>=? AND assignment=?",
            params![canonical(job),spent,!done,row.number,spent,spent,canonical(&json!(row))])?==1,"STALE_JOB");
        Ok(())
    }
    pub fn summary(&self) -> Result<Value> {
        if !self.0.is_autocommit() {
            return self.summary_in_transaction();
        }
        let tx = self.0.unchecked_transaction()?;
        let summary = self.summary_in_transaction()?;
        tx.commit()?;
        Ok(summary)
    }
    fn summary_in_transaction(&self) -> Result<Value> {
        let latest = self
            .0
            .query_row(
                "SELECT report FROM slots WHERE finished IS NOT NULL ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
            .map(decode)
            .transpose()?
            .unwrap_or_else(|| json!({"decision":"READY"}));
        let scan = self.scan(None)?;
        let (count, reserved, spent) = self.usage()?;
        let check = if scan["selected"]["id"]
            .as_str()
            .is_some_and(|id| scan["issues"][id].is_object())
        {
            self.0
                .query_row(
                    "SELECT result FROM issue_checks WHERE number=?",
                    [count],
                    |r| r.get::<_, Vec<u8>>(0),
                )
                .optional()?
                .map(decode)
                .transpose()?
        } else {
            None
        };
        let stopped = self.reason()?;
        let mut guidance = BTreeMap::new();
        if let Some(check) = check.as_ref().filter(|c| {
            matches!(
                stopped.as_deref(),
                Some("ISSUE_BLOCKED" | "ISSUE_ESCALATED")
            ) && c["reason"].as_str() == stopped.as_deref()
        }) {
            if let Some(text) = feedback::comment(&check["issue"]["readiness"], true) {
                guidance.insert(check["id"].as_str().context("MISSING_PROFILE")?, text);
            }
        } else if stopped.is_none()
            && (latest["reason"].is_null() || latest["reason"] == "GITHUB_PUBLICATION_HELD")
        {
            if let Some(issues) = scan["issues"].as_object() {
                for (id, issue) in issues {
                    if let Some(text) = feedback::comment(&issue["readiness"], false) {
                        guidance.insert(id.as_str(), text);
                    }
                }
            }
        }
        let decision = if stopped.is_some() {
            json!("SUSPENDED")
        } else {
            latest["decision"].clone()
        };
        let sealed = self.sealed()?;
        let grant = &sealed["data"];
        let settings = &grant["settings"];
        let orders = self.orders()?;
        let github = self.publications()?;
        let states = issue_states(settings, &scan, &orders, &github, stopped.is_some())?;
        let development = settings["repository"].as_str().map(|name| {
            json!({
                "repository":name,"repositoryId":grant["repository_id"],"repo":settings["repo"],
                "target":settings["target"],"base":grant["base"]
            })
        });
        Ok(
            json!({"mode":"qualification","development":development,"sourceChecks":scan["sourceChecks"],"decision":decision,"reason":stopped.as_ref().map_or_else(||latest["reason"].clone(),|s|json!(s)),
            "next":self.due()?,"count":count,"reserved":reserved,"spent":spent,"orders":orders,
            "last":latest,"ranking":scan["ranking"],"excluded":scan["excluded"],"candidates":scan["candidates"],
            "issues":scan["issues"],"issueStates":states,"issueWaits":scan["issueWaits"],"issueReads":scan["issueReads"],"lastIssueCheck":check,"github":github,"guidance":guidance}),
        )
    }
}
