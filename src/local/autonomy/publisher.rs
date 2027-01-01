use super::{
    policy::{Entry, GithubWrite},
    *,
};
use crate::discovery::publication::{self, Post, Target};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};

#[derive(Clone, Copy)]
pub(super) struct Publisher {
    pub find: fn(&Post<'_>, &str, u64) -> Result<Option<u64>>,
    pub send: fn(&Post<'_>, u64) -> Result<u64>,
}

#[derive(Clone, Copy)]
enum Trigger<'a> {
    Selection(&'a Value),
    Suspension(&'a Value),
}

impl Publisher {
    pub fn github() -> Self {
        Self {
            find: publication::find,
            send: publication::send,
        }
    }
}

impl Grant {
    fn target(&self) -> Result<Target<'_>> {
        let name = self
            .settings
            .repository
            .as_deref()
            .context("UNBOUND_GITHUB_REPOSITORY")?;
        let node_id = self
            .repository_id
            .as_deref()
            .context("UNBOUND_GITHUB_REPOSITORY")?;
        Ok(Target { name, node_id })
    }

    pub fn reference(&self, entry: &Entry, db: &Store) -> Result<Option<IssueRef>> {
        if entry.github_write != Some(GithubWrite::CreateAndComment) {
            return Ok(entry.issue.clone());
        }
        let target = self.target()?;
        Ok(db
            .receipt(&entry.creation_key(target))?
            .flatten()
            .map(|number| IssueRef {
                repository: target.name.into(),
                number,
            }))
    }

    pub fn assess(
        &self,
        entry: &Entry,
        reference: &IssueRef,
        read: IssueReader,
        deadline: u64,
    ) -> Result<CheckedIssue> {
        let target = self.target()?;
        ensure!(
            reference.repository == target.name,
            "DEVELOPMENT_REPOSITORY_MISMATCH"
        );
        let issue = read(reference, deadline)?;
        ensure!(
            target.name.eq_ignore_ascii_case(&issue.snapshot.repository)
                && target.node_id == issue.snapshot.repository_id
                && issue.snapshot.number == reference.number,
            "GITHUB_REPOSITORY_CHANGED"
        );
        Ok(CheckedIssue::assess(issue, &entry.api))
    }
}

impl Entry {
    fn creation_key(&self, target: Target<'_>) -> String {
        hash(&json!(["issue", target.node_id, self.rule.id, self.api]))
    }

    fn draft(&self, marker: &str) -> (String, String) {
        let api = &self.api;
        let [(_, p, n), (_, q, m)] = api.public_cases();
        let title = format!("[swdf 検証] {} の戻り値を受入条件に合わせる", api.method);
        let body = format!(
            "## 目的\nローカル試験用の監視で目標未達を検出しました。再現入力で誤った真偽値を返す問題を修正します。\n\nこの Issue は swdf が自動起票した検証用です。公開リポジトリのコード変更は対象外です。\n管理番号 `{marker}`\n\n## 対象\n{}#{}\n\n## 再現手順\n{}({p}, {n})\n\n## 受入条件\n- ({p}, {n}) -> {}\n- ({q}, {m}) -> {}",
            api.file,
            api.method,
            api.method,
            api.expected(p, n),
            api.expected(q, m)
        );
        (title, body)
    }
}

impl Store {
    fn receipt(&self, key: &str) -> Result<Option<Option<u64>>> {
        Ok(self
            .0
            .query_row("SELECT remote FROM publications WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn publications(&self) -> Result<Value> {
        if !self.0.table_exists(None, "publications")? {
            return Ok(json!([]));
        }
        let mut records = self
            .0
            .prepare("SELECT * FROM publications ORDER BY rowid")?;
        let has_target = records.column_names().contains(&"repository");
        let rows = records.query_map([], |r| {
            let remote = r.get::<_, Option<u64>>("remote")?;
            let (repository, repository_id) = if has_target {
                (
                    Some(r.get::<_, String>("repository")?),
                    Some(r.get::<_, String>("repository_id")?),
                )
            } else {
                (None, None)
            };
            Ok(
                json!({"profile":r.get::<_,String>("profile")?,"kind":r.get::<_,String>("kind")?,
                "repository":repository,"repositoryId":repository_id,
                "status":if remote.is_some() {"CONFIRMED"} else {"UNKNOWN"}, "remoteId":remote}),
            )
        })?;
        Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
    }
}

impl Host<'_> {
    fn check_publication(&self, suspended: bool) -> Result<()> {
        let now = self.clock.now();
        ensure!(now < self.deadline, "SLOT_EXPIRED");
        if !suspended {
            return self.enforce_safety();
        }
        // 本文に起因する停止だけが停止理由の通知を許す。取消しや別の停止が重なったら送信しない。
        ensure!(
            self.grant.assets == self.grant.settings.assets(),
            "QUALIFICATION_CHANGED"
        );
        self.db.record_signals(&simulation(self.dir)?, now, None)?;
        self.db.verify_authority(&self.authority, now)?;
        self.origin
            .check(&self.grant, self.deadline.min(self.grant.expires))?;
        let checked = self.clock.now();
        ensure!(checked < self.deadline, "SLOT_EXPIRED");
        self.db.verify_authority(&self.authority, checked)?;
        self.check_suspension_notification()
    }

    fn check_suspension_notification(&self) -> Result<()> {
        ensure!(self.db.0.query_row(
            "SELECT count(*)=1 AND min(reason) IN ('ISSUE_BLOCKED','ISSUE_ESCALATED') FROM stops",
            [], |r|r.get::<_,bool>(0))?, "PUBLICATION_STOPPED");
        Ok(())
    }

    fn claim_publication(
        &self,
        entry: &Entry,
        key: &str,
        kind: &str,
        trigger: Trigger<'_>,
    ) -> Result<()> {
        let target = self.grant.target()?;
        let before = self.clock.now();
        // 読取後に書込を待つと、その間に確定した取消しを見落とす。
        let tx = Transaction::new_unchecked(&self.db.0, TransactionBehavior::Immediate)?;
        let source = match trigger {
            Trigger::Selection(proof) if kind == "CREATE" => Some(self.db.recheck_source(proof)),
            _ => None,
        };
        let now = self.clock.now();
        ensure!(now >= before, "CLOCK_ROLLBACK");
        if matches!(trigger, Trigger::Suspension(_)) {
            ensure!(now < self.deadline, "SLOT_EXPIRED");
            self.db.verify_authority(&self.authority, now)?;
            self.check_suspension_notification()?;
        } else {
            self.allowed_at(now)?;
        }
        if let Some(snapshot) = source {
            snapshot?.check_age(now, self.grant.settings.max_age_seconds)?;
        }
        tx.execute(
            "INSERT INTO publications(key,profile,kind,repository,repository_id) VALUES(?,?,?,?,?)",
            params![key, entry.rule.id, kind, target.name, target.node_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn publish(&self, entry: &Entry, trigger: Trigger<'_>) -> Result<bool> {
        let Some(mode) = entry.github_write else {
            return Ok(false);
        };
        let target = self.grant.target()?;
        let (issue, suspended) = match trigger {
            Trigger::Selection(proof) => (&proof["issues"][&entry.rule.id], false),
            Trigger::Suspension(issue) => (issue, true),
        };
        let create = issue.is_null();
        let (kind, key) = if create {
            ensure!(
                mode == GithubWrite::CreateAndComment && !suspended,
                "UNBOUND_GITHUB_ISSUE"
            );
            ("CREATE", entry.creation_key(target))
        } else {
            (
                "COMMENT",
                hash(&json!([
                    "comment",
                    target.node_id,
                    issue["nodeId"],
                    issue["bodyDigest"],
                    issue["readiness"],
                    suspended
                ])),
            )
        };
        let receipt = self.db.receipt(&key)?;
        if receipt.flatten().is_some() {
            return Ok(false);
        }
        let marker = format!("swdf-{key}");
        let (title, body);
        let post = if create {
            (title, body) = entry.draft(&marker);
            Post::Create {
                target,
                title: &title,
                body: &body,
            }
        } else {
            let Some(message) = feedback::comment(&issue["readiness"], suspended) else {
                return Ok(false);
            };
            let reference = self
                .grant
                .reference(entry, &self.db)?
                .context("UNBOUND_GITHUB_ISSUE")?;
            ensure!(
                reference.repository == target.name
                    && issue["repository"] == target.name
                    && issue["repositoryId"] == target.node_id
                    && issue["number"] == reference.number,
                "INVALID_GITHUB_WRITE_SCOPE"
            );
            body = format!("{message}\n\n<!-- {marker} -->");
            Post::Comment {
                target,
                number: reference.number,
                node_id: issue["nodeId"]
                    .as_str()
                    .context("GITHUB_ISSUE_UNAVAILABLE")?,
                body: &body,
            }
        };
        let deadline = self.deadline.min(self.grant.expires);
        self.check_publication(suspended)?;
        let found = (self.publisher.find)(&post, &marker, deadline)?;
        let remote = if let Some(id) = found {
            id
        } else {
            ensure!(receipt.is_none(), "GITHUB_POST_UNKNOWN");
            if let Some(reference) = self.grant.reference(entry, &self.db)? {
                let fresh = self
                    .grant
                    .assess(entry, &reference, self.read_issue, deadline)?;
                ensure!(json!(fresh) == *issue, "GITHUB_POST_STALE");
            }
            self.check_publication(suspended)?;
            // 応答を失った場合はマーカーを照会する。二重投稿を防ぐため送信権を再発行しない。
            self.claim_publication(entry, &key, kind, trigger)?;
            (self.publisher.send)(&post, deadline)
                .map_err(|_| anyhow::anyhow!("GITHUB_POST_UNKNOWN"))?
        };
        ensure!(remote > 0, "GITHUB_POST_UNKNOWN");
        if create {
            for other in &self.grant.settings.profiles {
                if self.grant.reference(other, &self.db)?.is_some_and(|i| {
                    i.repository.eq_ignore_ascii_case(target.name) && i.number == remote
                }) {
                    bail!("DUPLICATE_GITHUB_ISSUE");
                }
            }
        }
        self.db.0.execute("INSERT INTO publications(key,profile,kind,repository,repository_id,remote) VALUES(?,?,?,?,?,?) ON CONFLICT(key) DO UPDATE SET remote=excluded.remote",
            params![key,entry.rule.id,kind,target.name,target.node_id,remote])?;
        Ok(true)
    }

    pub fn publish_before_selection(&self, proof: &Value) -> Result<Option<Value>> {
        let selected = proof["selected"]["id"]
            .as_str()
            .map(|id| self.grant.settings.entry(id))
            .transpose()?;
        let create = selected.filter(|entry| {
            entry.github_write == Some(GithubWrite::CreateAndComment)
                && proof["issues"][&entry.rule.id].is_null()
        });
        let reads = proof["issueReads"]
            .as_array()
            .context("MISSING_ISSUE_READS")?;
        for entry in &self.grant.settings.profiles {
            let id = &entry.rule.id;
            let should_publish = match create {
                Some(target) => *id == target.rule.id,
                None => entry.github_write.is_some() && reads.iter().any(|name| name == id),
            };
            if !should_publish {
                continue;
            }
            let report = match self.publish(entry, Trigger::Selection(proof)) {
                Ok(false) => continue,
                Ok(true) => json!({"decision":"IDLE","github":{"profile":id,"status":"CONFIRMED"}}),
                Err(error) => {
                    let reason = error.to_string();
                    if !matches!(
                        reason.as_str(),
                        "GITHUB_WRITE_TOKEN_REQUIRED"
                            | "GITHUB_PUBLICATION_UNAVAILABLE"
                            | "GITHUB_PUBLICATION_CONFLICT"
                            | "GITHUB_POST_STALE"
                            | "GITHUB_POST_UNKNOWN"
                            | "GITHUB_PUBLICATION_TARGET_MISMATCH"
                    ) {
                        return Err(error);
                    }
                    json!({"decision":"HELD","reason":"GITHUB_PUBLICATION_HELD",
                        "github":{"profile":id,"error":reason}})
                }
            };
            return Ok(Some(report));
        }
        Ok(None)
    }

    fn publish_suspension(&self) -> Result<bool> {
        if !matches!(
            self.db.reason()?.as_deref(),
            Some("ISSUE_BLOCKED" | "ISSUE_ESCALATED")
        ) {
            return Ok(false);
        }
        let summary = self.db.summary()?;
        let check = &summary["lastIssueCheck"];
        ensure!(check["reason"] == summary["reason"], "GITHUB_POST_STALE");
        let entry = self
            .grant
            .settings
            .entry(check["id"].as_str().context("MISSING_PROFILE")?)?;
        self.publish(entry, Trigger::Suspension(&check["issue"]))
    }

    pub fn notify_suspension(&self, report: &mut Value) {
        if !self
            .grant
            .settings
            .profiles
            .iter()
            .any(|e| e.github_write.is_some())
        {
            return;
        }
        match self.publish_suspension() {
            Ok(false) => {}
            Ok(true) => report["github"] = json!({"status":"CONFIRMED"}),
            Err(error) => report["github"] = json!({"error":error.to_string()}),
        }
    }
}
