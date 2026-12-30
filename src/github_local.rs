use crate::{
    candidate_git::{git, git_output},
    digest,
    github::{MAX_ID, Remote, Repository, STATUS, id, local_commit, oid, text},
};
use anyhow::{Result, bail, ensure};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

pub struct Local {
    repo: Repository,
    db: Connection,
    policy: Value,
}

impl Local {
    pub fn new(dir: &Path, config: &Value, db_path: &Path) -> Result<Self> {
        ensure!(config["mode"] == "local", "MODE");
        let actors = json!({"name":format!("local/{}",config["repo"]),"publisher":"local-publisher",
            "statusActor":"local-verifier","merger":"local-merger"});
        let repo = Repository::new(dir, config, &actors)?;
        let db = Connection::open(db_path)?;
        db.busy_timeout(Duration::from_secs(10))?;
        db.execute_batch("
            CREATE TABLE IF NOT EXISTS local_pulls(
              number INTEGER PRIMARY KEY, repo INTEGER, branch TEXT, data TEXT, UNIQUE(repo, branch));
            CREATE TABLE IF NOT EXISTS local_statuses(
              repo INTEGER, sha TEXT, name TEXT, data TEXT, PRIMARY KEY(repo, sha, name));
            CREATE TABLE IF NOT EXISTS local_requests(repo INTEGER, work TEXT, kind TEXT, digest TEXT);
        ")?;
        let policy = json!({"strict":true,"pullRequired":true,"mergeCommit":true,"noBypass":true,
            "noForce":true,"noDeletion":true,"noQueue":true,"locked":true,
            "required":[{"name":STATUS,"app":config["app"]}],"expiresAt":MAX_ID});
        Ok(Self { repo, db, policy })
    }

    fn repo_id(&self) -> Result<u64> {
        id(&self.repo.identity["repo"])
    }

    fn resolve(&self, name: &str) -> Result<Option<String>> {
        let result = git_output(
            &self.repo.dir,
            &["rev-parse", "--verify", "--quiet", "--end-of-options", name],
            None,
        )?;
        match result.status.code() {
            Some(0) => Ok(Some(String::from_utf8(result.stdout)?.trim().to_owned())),
            Some(1) => Ok(None),
            _ => bail!("GIT_REF"),
        }
    }

    pub fn ref_sha(&self, name: &str) -> Result<Option<String>> {
        self.resolve(&format!("refs/heads/{name}"))
    }

    pub fn commit(&self, sha: &str) -> Result<Value> {
        local_commit(&self.repo.dir, oid(&json!(sha))?)
    }

    pub fn requests(&self, work_id: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .db
            .prepare("SELECT kind FROM local_requests WHERE repo=? AND work=? ORDER BY rowid")?;
        let rows = stmt.query_map(params![self.repo_id()?, work_id], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn merge_ref(&self, p: &Value) -> String {
        let key = digest(&json!([
            p["repo"],
            p["number"],
            p["branch"],
            p["head"],
            p["target"],
            p["base"],
            p["creator"],
            p["body"],
            self.repo.identity["merger"]
        ]));
        format!("refs/swdf/local-merges/{key}")
    }

    fn current_pull(&self, mut pull: Value, number: u64) -> Result<Value> {
        pull["number"] = json!(number);
        if let Some(merge) = self.resolve(&self.merge_ref(&pull))? {
            pull["open"] = json!(false);
            pull["closed"] = json!(true);
            pull["merged"] = json!(true);
            pull["merger"] = self.repo.identity["merger"].clone();
            pull["merge"] = json!(merge);
        } else {
            pull["base"] = json!(self.ref_sha(text(&pull["target"])?)?);
            pull["head"] = json!(self.ref_sha(text(&pull["branch"])?)?);
        }
        Ok(pull)
    }

    pub fn pull(&self, number: u64) -> Result<Value> {
        let data: String = self.db.query_row(
            "SELECT data FROM local_pulls WHERE repo=? AND number=?",
            params![self.repo_id()?, number],
            |row| row.get(0),
        )?;
        self.current_pull(serde_json::from_str(&data)?, number)
    }

    fn merge_commit(&self, r: &Value, title: &str) -> Result<String> {
        let result = git(
            &self.repo.dir,
            &[
                "commit-tree",
                oid(&r["tree"])?,
                "-p",
                oid(&r["base"])?,
                "-p",
                oid(&r["head"])?,
                "-m",
                title,
            ],
            None,
        )?;
        Ok(result.trim().to_owned())
    }

    fn merge(&self, r: &Value) -> Result<Value> {
        let pull = self.pull(id(&r["pr"])?)?;
        let head = oid(&r["body"]["sha"])?;
        if pull["head"] != head {
            return Ok(json!({"code":409}));
        }
        if pull["open"] != true
            || pull["eligible"] != true
            || pull["base"] != r["base"]
            || self.policy["strict"] != true
        {
            return Ok(json!({"code":405}));
        }
        let branch = text(&r["branch"])?;
        let target = text(&r["target"])?;
        let base = oid(&r["base"])?;
        let sha = self.merge_commit(r, &format!("Merge {branch}"))?;
        let record = self.merge_ref(&pull);
        // Separate SQLite updates could lose the PR outcome after Git advances the branch.
        let changes = format!(
            "verify refs/heads/{branch} {head}\nupdate refs/heads/{target} {sha} {base}\ncreate {record} {sha}\n"
        );
        git(
            &self.repo.dir,
            &["update-ref", "--stdin"],
            Some(changes.as_bytes()),
        )?;
        Ok(json!({"code":200,"sha":sha}))
    }
}

impl Remote for Local {
    fn repository(&self) -> &Repository {
        &self.repo
    }
    fn identity(&self) -> Result<()> {
        Ok(())
    }
    fn policy(&self, _: &Value) -> Result<Value> {
        Ok(self.policy.clone())
    }
    fn ref_sha(&self, name: &str) -> Result<Option<String>> {
        self.ref_sha(name)
    }
    fn commit(&self, sha: &str) -> Result<Value> {
        self.commit(sha)
    }
    fn pull(&self, number: u64) -> Result<Value> {
        self.pull(number)
    }

    fn in_history(&self, sha: &str, marker: &str) -> Result<bool> {
        Ok(!git(
            &self.repo.dir,
            &[
                "log",
                "--format=%H",
                "-1",
                &format!("--grep=^{marker}$"),
                sha,
                "--",
            ],
            None,
        )?
        .is_empty())
    }

    fn contains(&self, tip: &str, merge: &str) -> Result<bool> {
        let result = git_output(
            &self.repo.dir,
            &["merge-base", "--is-ancestor", merge, tip],
            None,
        )?;
        match result.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => bail!("GIT_HISTORY"),
        }
    }

    fn pulls(&self, branch: &str, marker: &str) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare("SELECT number,data FROM local_pulls WHERE repo=?")?;
        let mut rows = stmt.query([self.repo_id()?])?;
        let mut pulls = Vec::new();
        while let Some(row) = rows.next()? {
            let pull: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
            if pull["branch"] == branch || text(&pull["body"])?.contains(&format!("    {marker}\n"))
            {
                pulls.push(self.current_pull(pull, row.get(0)?)?);
            }
        }
        Ok(pulls)
    }

    fn checks(&self, sha: &str) -> Result<Vec<Value>> {
        let mut stmt = self
            .db
            .prepare("SELECT data FROM local_statuses WHERE repo=? AND sha=?")?;
        let rows = stmt.query_map(params![self.repo_id()?, sha], |row| row.get::<_, String>(0))?;
        rows.map(|data| Ok(serde_json::from_str(&data?)?)).collect()
    }

    fn write(&self, r: &Value, allowed: &dyn Fn() -> bool) -> Result<Value> {
        ensure!(allowed(), "DISPATCH_STOPPED");
        let repo = self.repo_id()?;
        let kind = text(&r["kind"])?;
        let branch = text(&r["branch"])?;
        let head = oid(&r["head"])?;
        let body = &r["body"];
        self.db.execute(
            "INSERT INTO local_requests VALUES (?,?,?,?)",
            params![repo, text(&r["workId"])?, kind, digest(r)],
        )?;
        match kind {
            "createRef" => {
                if self.ref_sha(branch)?.is_some() {
                    return Ok(json!({"code":422}));
                }
                git(
                    &self.repo.dir,
                    &["update-ref", text(&body["ref"])?, head, &"0".repeat(40)],
                    None,
                )?;
                Ok(json!({"code":201}))
            }
            "createPR" => {
                if self.ref_sha(branch)?.as_deref() != Some(head)
                    || self.ref_sha(text(&body["base"])?)?.as_deref() != Some(oid(&r["base"])?)
                {
                    return Ok(json!({"code":422}));
                }
                let preview = self.merge_commit(r, &format!("Preview {branch}"))?;
                let data = json!({"repo":repo,"headRepo":repo,"branch":branch,"head":head,"target":body["base"],"base":r["base"],
                    "creator":self.repo.identity["publisher"],"body":body["body"],"open":true,"closed":false,
                    "draft":body["draft"],"merged":false,"auto":false,"mergeable":true,"eligible":true,"preview":preview});
                self.db.execute(
                    "INSERT INTO local_pulls(repo,branch,data) VALUES (?,?,?)",
                    params![repo, branch, data.to_string()],
                )?;
                Ok(json!({"code":201,"pr":self.db.last_insert_rowid()}))
            }
            "publishStatus" => {
                let data = json!({"type":"status","name":body["context"],"result":body["state"],"sha":r["sha"],
                    "app":r["app"],"description":body["description"]});
                self.db.execute(
                    "INSERT INTO local_statuses VALUES (?,?,?,?)",
                    params![repo, oid(&r["sha"])?, STATUS, data.to_string()],
                )?;
                Ok(json!({"code":201}))
            }
            "merge" => self.merge(r),
            _ => bail!("OPERATION"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{
        Github,
        fixtures::{advance, fixture},
    };
    use tempfile::TempDir;

    struct Trial {
        root: TempDir,
        config: Value,
        ctx: Value,
    }

    impl Trial {
        fn new() -> Result<Self> {
            let root = tempfile::tempdir()?;
            let ctx = fixture(&root.path().join("repo"))?;
            let config = json!({"mode":"local","repo":ctx["order"]["repo"],"target":ctx["order"]["target"],"app":ctx["plan"]["app"]});
            Ok(Self { root, config, ctx })
        }
        fn open(&self) -> Result<Local> {
            Local::new(
                &self.root.path().join("repo"),
                &self.config,
                &self.root.path().join("local.sqlite"),
            )
        }
    }

    fn move_branch(repo: &Local, name: &str, tree: &str) -> Result<String> {
        let old = repo.ref_sha(name)?.unwrap();
        let new = git(
            &repo.repo.dir,
            &[
                "commit-tree",
                tree,
                "-p",
                &old,
                "-m",
                "Another accepted change",
            ],
            None,
        )?;
        git(
            &repo.repo.dir,
            &[
                "update-ref",
                &format!("refs/heads/{name}"),
                new.trim(),
                &old,
            ],
            None,
        )?;
        Ok(new.trim().to_string())
    }

    #[test]
    fn a08_guards_and_status_target_are_checked_before_each_write() -> Result<()> {
        let mut trial = Trial::new()?;
        let mut repo = trial.open()?;
        assert!(repo.identifies(&trial.config));
        assert!(!repo.identifies(&json!({"mode":"auto"})));
        repo.admit(&trial.ctx["order"])?;
        for flag in [
            "strict",
            "pullRequired",
            "mergeCommit",
            "noBypass",
            "noForce",
            "noDeletion",
            "noQueue",
            "locked",
        ] {
            repo.policy[flag] = json!(false);
            assert_eq!(
                repo.prepare("createRef", &trial.ctx)
                    .unwrap_err()
                    .to_string(),
                "PROTECTION"
            );
            repo.policy[flag] = json!(true);
        }
        repo.policy["required"][0]["app"] = json!(100002);
        assert_eq!(
            repo.prepare("createRef", &trial.ctx)
                .unwrap_err()
                .to_string(),
            "PROTECTION"
        );
        repo.policy["required"][0]["app"] = trial.config["app"].clone();
        advance(&repo, &mut trial.ctx, "publishStatus")?;
        let preview = repo.pull(1)?["preview"].clone();
        repo.db.execute(
            "INSERT INTO local_statuses VALUES(?,?,?,?)",
            params![
                repo.repo_id()?,
                text(&preview)?,
                "ci",
                json!({"name":"ci"}).to_string()
            ],
        )?;
        assert_eq!(
            repo.prepare("merge", &trial.ctx).unwrap_err().to_string(),
            "STATUS_TARGET"
        );
        assert_eq!(
            repo.requests("PAGER-17")?,
            ["createRef", "createPR", "publishStatus"]
        );
        Ok(())
    }

    #[test]
    fn a09_a13_reconcile_a_lost_merge_after_tip_advances_without_resending() -> Result<()> {
        let mut trial = Trial::new()?;
        let repo = trial.open()?;
        advance(&repo, &mut trial.ctx, "publishStatus")?;
        let prepared = repo.prepare("merge", &trial.ctx)?;
        let request = &prepared["request"];
        assert_eq!(repo.observe(request, &Value::Null)?["state"], "UNKNOWN");
        repo.db.execute_batch(
            "CREATE TEMP TRIGGER lost BEFORE UPDATE ON local_pulls BEGIN SELECT RAISE(IGNORE); END",
        )?;
        let response = repo.send(request, &|_| true)?;
        let later = move_branch(&repo, "main", text(&request["tree"])?)?;
        drop(repo);
        let repo = trial.open()?;
        let result = repo.observe(request, &Value::Null)?;
        assert_eq!(result, json!({"state":"APPLIED","merge":response["sha"]}));
        assert_eq!(
            repo.commit(text(&result["merge"])?)?,
            json!({"tree":request["tree"],"parents":[request["base"],request["head"]]})
        );
        assert_eq!(
            repo.observe(request, &json!({"sha":later}))?["state"],
            "INCIDENT"
        );
        assert_eq!(
            repo.observe(request, &json!({"code":409}))?["state"],
            "INCIDENT"
        );
        assert_eq!(
            repo.send(request, &|_| true).unwrap_err().to_string(),
            "NOT_PREPARED"
        );
        assert_eq!(
            repo.requests("PAGER-17")?,
            ["createRef", "createPR", "publishStatus", "merge"]
        );
        Ok(())
    }

    #[test]
    fn a09_a13_an_unconfirmed_pull_with_a_moved_head_is_an_incident() -> Result<()> {
        let mut trial = Trial::new()?;
        let repo = trial.open()?;
        advance(&repo, &mut trial.ctx, "createRef")?;
        let prepared = repo.prepare("createPR", &trial.ctx)?;
        let request = &prepared["request"];
        assert_eq!(repo.observe(request, &Value::Null)?["state"], "UNKNOWN");
        let response = repo.send(request, &|_| true)?;
        move_branch(&repo, text(&request["branch"])?, text(&request["tree"])?)?;
        let next = trial.open()?;
        let list = next.pulls(text(&request["branch"])?, text(&request["marker"])?)?;
        assert_eq!(list, vec![next.pull(id(&response["pr"])?)?]);
        assert_eq!(next.observe(request, &Value::Null)?["state"], "INCIDENT");
        assert_eq!(next.requests("PAGER-17")?, ["createRef", "createPR"]);
        Ok(())
    }

    #[test]
    fn a11_concurrent_movement_before_and_after_the_last_read_blocks_merge() -> Result<()> {
        for (side, code) in [("target", 405), ("branch", 409)] {
            let mut trial = Trial::new()?;
            let repo = trial.open()?;
            advance(&repo, &mut trial.ctx, "publishStatus")?;
            let prepared = repo.prepare("merge", &trial.ctx)?;
            let request = &prepared["request"];
            move_branch(&repo, text(&request[side])?, text(&request["tree"])?)?;
            assert_eq!(
                repo.prepare("merge", &trial.ctx).unwrap_err().to_string(),
                "REF"
            );
            let before = repo.ref_sha("main")?;
            let response = repo.send(request, &|_| true)?;
            assert_eq!(response["code"], code);
            assert_eq!(
                repo.observe(request, &response)?,
                json!({"state":"REJECTED","reason":format!("HTTP_{code}")})
            );
            assert_eq!(repo.ref_sha("main")?, before);
        }
        Ok(())
    }

    #[test]
    fn a10_a14_a_prepared_request_cannot_be_substituted_or_reissued_after_revocation() -> Result<()>
    {
        let trial = Trial::new()?;
        let repo = trial.open()?;
        let prepared = repo.prepare("createRef", &trial.ctx)?;
        let request = &prepared["request"];
        let mut altered = request.clone();
        altered["body"]["ref"] = json!("refs/heads/main");
        assert_eq!(
            repo.send(&altered, &|_| true).unwrap_err().to_string(),
            "NOT_PREPARED"
        );
        assert_eq!(
            repo.send(request, &|_| false).unwrap_err().to_string(),
            "DISPATCH_STOPPED"
        );
        assert_eq!(
            repo.send(request, &|_| true).unwrap_err().to_string(),
            "NOT_PREPARED"
        );
        assert!(repo.requests("PAGER-17")?.is_empty());
        Ok(())
    }
}
