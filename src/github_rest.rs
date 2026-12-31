use crate::{
    candidate_git::{git, git_output},
    digest,
    github::{Remote, Repository, id, now, oid, text},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use reqwest::{
    Method,
    blocking::{Client, Response},
    header::{LINK, RETRY_AFTER},
    redirect,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fmt,
    io::Read,
    path::Path,
    sync::LazyLock,
    time::{Duration, SystemTime},
};

pub trait Broker {
    fn authorize(&self, scope: &Value) -> Result<Value>;
    fn attest(&self, facts: &Value) -> Result<Value>;
    fn verify_status(&self, _repo: u64, _sha: &str, _status: &Value) -> Result<Option<u64>> {
        Ok(None)
    }
    fn verify_run(&self, _repo: u64, _sha: &str, _run: &Value) -> Result<bool> {
        Ok(false)
    }
}

#[derive(Debug)]
pub(crate) struct RetryAfter(pub u64);

impl fmt::Display for RetryAfter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("READ_FAILED")
    }
}
impl std::error::Error for RetryAfter {}

fn retry_seconds(value: &str) -> u64 {
    if let Ok(seconds) = value.parse() {
        return seconds;
    }
    httpdate::parse_http_date(value)
        .ok()
        .and_then(|time| time.duration_since(SystemTime::now()).ok())
        .map_or(0, |delta| {
            delta.as_secs() + u64::from(delta.subsec_nanos() > 0)
        })
}

struct Reply {
    code: u16,
    data: Value,
    retry: u64,
    next: bool,
}

fn reply(response: Response) -> Result<Reply> {
    const LIMIT: u64 = 32 * 1024 * 1024;
    let code = response.status().as_u16();
    let headers = response.headers();
    let retry = headers
        .get(RETRY_AFTER)
        .and_then(|s| s.to_str().ok())
        .map_or(0, retry_seconds);
    let mut next = false;
    for header in headers.get_all(LINK) {
        let value = header.to_str().context("LINK")?;
        next |= value.contains("rel=\"next\"") || value.contains("rel=next");
    }
    let data = if response.status().is_success() {
        let mut bytes = Vec::new();
        response
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .context("READ_FAILED")?;
        ensure!(bytes.len() <= LIMIT as usize, "RESPONSE_SIZE");
        serde_json::from_slice(&bytes).context("FORMAT")?
    } else {
        Value::Null
    };
    Ok(Reply {
        code,
        data,
        retry,
        next,
    })
}

pub struct Rest {
    repo: Repository,
    broker: Box<dyn Broker>,
    client: Client,
    #[cfg(test)]
    transport: Option<Box<dyn Fn(reqwest::blocking::Request) -> Result<Reply>>>,
}

impl Rest {
    pub fn new(dir: &Path, config: &Value, broker: Box<dyn Broker>) -> Result<Self> {
        let actors = &config["github"];
        let publisher = id(&actors["publisher"])?;
        let merger = id(&actors["merger"])?;
        let verifier = id(&actors["statusActor"])?;
        ensure!(
            matches!(config["mode"].as_str(), Some("qualification" | "auto"))
                && (config["mode"] != "qualification" || config["testRepository"] == true)
                && Regex::new(r"^[a-zA-Z0-9_-]+/[a-zA-Z0-9_-][a-zA-Z0-9_.-]*$")?
                    .is_match(text(&actors["name"])?)
                && Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9_-]*$")?.is_match(text(&config["target"])?)
                && config["target"] != "HEAD"
                && publisher != merger
                && merger != verifier
                && publisher != verifier,
            "GITHUB_CONFIG"
        );
        let repo = Repository::new(dir, config, actors)?;
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .retry(reqwest::retry::never())
            .no_proxy()
            .pool_max_idle_per_host(0)
            .timeout(Duration::from_secs(20))
            .user_agent("SWDF")
            .build()?;
        Ok(Self {
            repo,
            broker,
            client,
            #[cfg(test)]
            transport: None,
        })
    }

    fn request(
        &self,
        path: &str,
        role: &str,
        body: &Value,
        op: &Value,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Reply> {
        let repo = &self.repo.identity;
        let route = format!("/repos/{}{path}", text(&repo["name"])?);
        let (method, actor) = match role {
            "reader" => (Method::GET, &Value::Null),
            "merger" => (Method::PUT, &repo["merger"]),
            "publisher" => (Method::POST, &repo["publisher"]),
            "verifier" => (Method::POST, &repo["statusActor"]),
            _ => bail!("ROLE"),
        };
        let scope = json!({"repo":repo["repo"],"name":repo["name"],"app":repo["app"],"actor":actor,
            "role":role,"method":method.as_str(),"path":route,"bodyDigest":digest(body),
            "operationDigest":(!op.is_null()).then(||digest(op))});
        let grant = self.broker.authorize(&scope).context("NO_GRANT")?;
        ensure!(grant["scopeDigest"] == digest(&scope), "NO_GRANT");
        let token = text(&grant["token"]).context("NO_GRANT")?;
        let mut builder = self
            .client
            .request(method, format!("https://api.github.com{route}"))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2026-03-10")
            .bearer_auth(token);
        if role != "reader" {
            builder = builder.json(body);
        }
        let request = builder.build().context("REQUEST")?;
        if role != "reader" {
            ensure!(allowed(), "DISPATCH_STOPPED");
        }
        ensure!(
            id(&grant["expiresAt"]).is_ok_and(|expiry| now().is_ok_and(|at| at < expiry)),
            "NO_GRANT"
        );
        #[cfg(test)]
        if let Some(send) = &self.transport {
            return send(request);
        }
        reply(self.client.execute(request).context("TRANSPORT")?)
    }

    fn read(&self, path: &str) -> Result<Reply> {
        self.request(path, "reader", &Value::Null, &Value::Null, &|| false)
    }

    fn get(&self, path: &str) -> Result<Reply> {
        let result = self.read(path)?;
        if result.code != 200 {
            return Err(RetryAfter(result.retry).into());
        }
        Ok(result)
    }

    fn list(&self, path: &str, field: Option<&str>) -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        let separator = if path.contains('?') { '&' } else { '?' };
        for page in 1..=10000 {
            let result = self.get(&format!("{path}{separator}per_page=100&page={page}"))?;
            let batch = field
                .map_or(&result.data, |k| &result.data[k])
                .as_array()
                .context("LIST")?;
            rows.extend(batch.iter().cloned());
            if !result.next {
                ensure!(
                    field.is_none() || result.data["total_count"] == rows.len(),
                    "INCOMPLETE"
                );
                return Ok(rows);
            }
            ensure!(!batch.is_empty(), "INCOMPLETE");
        }
        bail!("INCOMPLETE")
    }

    fn details(&self) -> Result<Value> {
        let data = self.get("")?.data;
        ensure!(
            data["id"] == self.repo.identity["repo"]
                && data["full_name"] == self.repo.identity["name"]
                && data["fork"] == false,
            "IDENTITY"
        );
        Ok(data)
    }

    fn transfer(&self, request: &Value, allowed: &dyn Fn() -> bool) -> Result<()> {
        let (tree, base, commit) = objects(&self.repo.dir, request)?;
        let send = |path: &str, body: Value, sha: &Value| -> Result<()> {
            let result = self.request(path, "publisher", &body, request, allowed)?;
            ensure!(result.code == 201 && result.data["sha"] == *sha, "TRANSFER");
            Ok(())
        };
        for entry in &tree {
            let output = git_output(
                &self.repo.dir,
                &["cat-file", "blob", oid(&entry["sha"])?],
                None,
            )?;
            ensure!(output.status.success(), "GIT");
            send(
                "/git/blobs",
                json!({"encoding":"base64","content":STANDARD.encode(output.stdout)}),
                &entry["sha"],
            )?;
        }
        send(
            "/git/trees",
            json!({"base_tree":base,"tree":tree}),
            &request["tree"],
        )?;
        send("/git/commits", commit, &request["head"])
    }
}

fn objects(dir: &Path, r: &Value) -> Result<(Vec<Value>, String, Value)> {
    let head = oid(&r["head"])?;
    let base = oid(&r["base"])?;
    let diff = git(
        dir,
        &[
            "diff-tree",
            "-r",
            "--no-renames",
            "--no-abbrev",
            "--raw",
            "-z",
            base,
            head,
            "--",
        ],
        None,
    )?;
    let mut rows = diff.split_terminator('\0');
    let mut tree = Vec::new();
    let modified = r["modified"].as_array().context("SCOPE")?;
    let mut expected = modified.iter().map(text).collect::<Result<BTreeSet<_>>>()?;
    ensure!(
        !modified.is_empty() && expected.len() == modified.len(),
        "SCOPE"
    );
    while let Some(info) = rows.next() {
        let path = rows.next().context("SCOPE")?;
        let columns = info.split(' ').collect::<Vec<_>>();
        let [old, mode, _, sha, "M"] = columns.as_slice() else {
            bail!("SCOPE")
        };
        ensure!(
            matches!(*mode, "100644" | "100755")
                && old.strip_prefix(':') == Some(*mode)
                && expected.remove(path),
            "SCOPE"
        );
        oid(&json!(sha))?;
        tree.push(json!({"path":path,"mode":mode,"type":"blob","sha":sha}));
    }
    ensure!(expected.is_empty(), "SCOPE");
    let raw = git(dir, &["cat-file", "commit", head], None)?;
    let (headers, message) = raw.split_once("\n\n").context("COMMIT")?;
    let dates = git(
        dir,
        &["show", "--no-patch", "--format=%aI%n%cI", head, "--"],
        None,
    )?;
    let mut dates = dates.lines();
    let mut person = |role: &str| -> Result<Value> {
        static ACTOR: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^([^<>]+) <([^<>]+)> [0-9]+ \+0000$").unwrap());
        let line = headers
            .lines()
            .find_map(|line| line.strip_prefix(role))
            .context("COMMIT")?;
        let parts = ACTOR.captures(line).context("COMMIT")?;
        let date = dates
            .next()
            .and_then(|d| d.strip_suffix("+00:00").or_else(|| d.strip_suffix('Z')))
            .context("COMMIT")?;
        Ok(json!({"name":parts[1],"email":parts[2],"date":format!("{date}Z")}))
    };
    let commit = json!({"tree":r["tree"],"parents":[base],"author":person("author ")?,
        "committer":person("committer ")?,"message":message});
    let base_tree = git(dir, &["rev-parse", &format!("{base}^{{tree}}")], None)?;
    Ok((tree, base_tree.trim().to_owned(), commit))
}

fn normalize(p: &Value) -> Value {
    let computing = p.get("mergeable") == Some(&Value::Null)
        && p["mergeable_state"] == "unknown"
        && p.get("merge_commit_sha")
            .is_some_and(|sha| sha.is_null() || oid(sha).is_ok());
    let mergeable = p["mergeable"] == true
        && matches!(
            p["mergeable_state"].as_str(),
            Some("clean" | "blocked" | "unstable" | "has_hooks")
        );
    json!({
        "number":p["number"],"repo":p["base"]["repo"]["id"],"headRepo":p["head"]["repo"]["id"],"creator":p["user"]["id"],
        "branch":p["head"]["ref"],"head":p["head"]["sha"],"target":p["base"]["ref"],"base":p["base"]["sha"],"body":p["body"],
        "open":p["state"]=="open","closed":p["state"]=="closed","draft":p["draft"],"merged":p["merged"],
        "auto":p.get("auto_merge")!=Some(&Value::Null),"mergeable":mergeable,"computing":computing,
        "eligible":p["mergeable_state"]=="clean",
        "preview":p["merge_commit_sha"],"merger":p["merged_by"]["id"],"merge":p["merge_commit_sha"]
    })
}

fn protection(repo: &Value, branch: &Value, rules: &[Value], grant: &Value) -> Result<Value> {
    let checks = &branch["required_status_checks"];
    let reviews = &branch["required_pull_request_reviews"];
    let empty = vec![];
    let mut required = checks["checks"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .map(|c| json!({"name":c["context"],"app":c["app_id"]}))
        .collect::<Vec<_>>();
    let has = |kind: &str| rules.iter().any(|r| r["type"] == kind);
    let mut strict = checks["strict"] == true;
    for rule in rules
        .iter()
        .filter(|r| r["type"] == "required_status_checks")
    {
        let params = &rule["parameters"];
        strict |= params["strict_required_status_checks_policy"] == true;
        for c in params["required_status_checks"]
            .as_array()
            .context("PROTECTION")?
        {
            let entry = json!({"name":c["context"],"app":c["integration_id"]});
            if !required.contains(&entry) {
                required.push(entry);
            }
        }
    }
    ensure!(
        checks["contexts"]
            .as_array()
            .unwrap_or(&empty)
            .iter()
            .all(|name| required.iter().any(|c| c["name"] == *name)),
        "UNBOUND_CHECK"
    );
    let merge_allowed = rules
        .iter()
        .filter(|r| r["type"] == "pull_request")
        .all(|r| {
            r["parameters"]
                .get("allowed_merge_methods")
                .is_none_or(|m| {
                    m.as_array()
                        .is_some_and(|methods| methods.iter().any(|s| s == "merge"))
                })
        });
    let bypass = reviews.get("bypass_pull_request_allowances");
    let no_bypass = bypass.is_none_or(|b| {
        b.as_object()
            .is_some_and(|o| o.values().all(|v| v.as_array().is_some_and(Vec::is_empty)))
    });
    Ok(json!({
        "pullRequired":reviews.is_object()||has("pull_request"),"strict":strict,
        "mergeCommit":repo["allow_merge_commit"]==true && branch["required_linear_history"]["enabled"]==false
            && !has("required_linear_history") && merge_allowed,
        "noBypass":branch["enforce_admins"]["enabled"]==true && no_bypass,
        "noForce":branch["allow_force_pushes"]["enabled"]==false || has("non_fast_forward"),
        "noDeletion":branch["allow_deletions"]["enabled"]==false || has("deletion"),
        "noQueue":!has("merge_queue"),"locked":true,"required":required,"expiresAt":grant["expiresAt"]
    }))
}

impl Remote for Rest {
    fn repository(&self) -> &Repository {
        &self.repo
    }
    fn identity(&self) -> Result<()> {
        self.details().map(|_| ())
    }

    fn policy(&self, r: &Value) -> Result<Value> {
        let info = self.details()?;
        let target = text(&self.repo.identity["target"])?;
        let branch = self.get(&format!("/branches/{target}/protection"))?.data;
        let rules = self.list(&format!("/rules/branches/{target}"), None)?;
        let facts = json!({"name":self.repo.identity["name"],"repo":self.repo.identity["repo"],
            "actor":self.repo.identity["statusActor"],"request":r,"branch":branch,"rules":rules});
        let grant = self.broker.attest(&facts).context("PROTECTION")?;
        let common = [
            "authorized",
            "rolesSeparated",
            "noBypass",
            "fixedProtection",
            "fixedTarget",
            "exclusiveMerger",
            "fixedChecks",
            "isolatedCI",
            "publicSummary",
        ];
        let merge = ["reviews", "conversations", "extraRules"];
        ensure!(
            grant["factsDigest"] == digest(&facts)
                && id(&grant["expiresAt"]).is_ok_and(|expiry| now().is_ok_and(|at| at < expiry))
                && common.iter().all(|k| grant[*k] == true)
                && (r["kind"] != "merge" || merge.iter().all(|k| grant[*k] == true)),
            "PROTECTION"
        );
        protection(&info, &branch, &rules, &grant)
    }

    fn ref_sha(&self, name: &str) -> Result<Option<String>> {
        let result = self.read(&format!("/git/ref/heads/{name}"))?;
        if result.code == 404 && name != self.repo.identity["target"] {
            return Ok(None);
        }
        if result.code != 200 {
            return Err(RetryAfter(result.retry).into());
        }
        ensure!(
            result.data["ref"] == format!("refs/heads/{name}")
                && result.data["object"]["type"] == "commit",
            "REF"
        );
        Ok(Some(oid(&result.data["object"]["sha"])?.to_owned()))
    }

    fn commit(&self, sha: &str) -> Result<Value> {
        let data = self.get(&format!("/git/commits/{sha}"))?.data;
        ensure!(data["sha"] == sha, "SHA");
        let parents = data["parents"]
            .as_array()
            .context("PARENT")?
            .iter()
            .map(|p| oid(&p["sha"]))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({"tree":oid(&data["tree"]["sha"])?,"parents":parents}))
    }

    fn in_history(&self, sha: &str, marker: &str) -> Result<bool> {
        for c in self.list(&format!("/commits?sha={sha}"), None)? {
            if text(&c["commit"]["message"])?
                .lines()
                .any(|line| line == marker)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn contains(&self, tip: &str, merge: &str) -> Result<bool> {
        if tip == merge {
            return Ok(true);
        }
        let data = self
            .get(&format!("/compare/{merge}...{tip}?per_page=1"))?
            .data;
        ensure!(
            data["base_commit"]["sha"] == merge && data["status"].is_string(),
            "COMPARE"
        );
        Ok(data["status"] == "ahead" && data["merge_base_commit"]["sha"] == merge)
    }

    fn pulls(&self, branch: &str, marker: &str) -> Result<Vec<Value>> {
        let marker = format!("    {marker}\n");
        Ok(self
            .list("/pulls?state=all", None)?
            .iter()
            .map(normalize)
            .filter(|p| {
                p["branch"] == branch || p["body"].as_str().is_some_and(|b| b.contains(&marker))
            })
            .collect())
    }

    fn pull(&self, number: u64) -> Result<Value> {
        Ok(normalize(&self.get(&format!("/pulls/{number}"))?.data))
    }

    fn checks(&self, sha: &str) -> Result<Vec<Value>> {
        let prefix = format!("/commits/{sha}");
        let statuses = self.list(&format!("{prefix}/statuses"), None)?;
        let runs = self.list(
            &format!("{prefix}/check-runs?filter=all"),
            Some("check_runs"),
        )?;
        let repo = &self.repo.identity;
        let mut checks = Vec::new();
        for row in statuses {
            let swdf =
                row["creator"]["id"] == repo["statusActor"] && row["creator"]["type"] == "Bot";
            let app = if swdf {
                Some(id(&repo["app"])?)
            } else {
                self.broker
                    .verify_status(id(&repo["repo"])?, sha, &row)?
                    .filter(|id| repo["app"] != *id)
            };
            checks.push(json!({"type":"status","name":text(&row["context"])?,"result":row["state"],
                "sha":sha,"description":row["description"],"app":app,"verified":!swdf && app.is_some()}));
        }
        for run in runs {
            let verified = self.broker.verify_run(id(&repo["repo"])?, sha, &run)?;
            let result = match (run["status"].as_str(), run.get("conclusion")) {
                (Some("completed"), Some(conclusion)) if conclusion == "success" => "success",
                (
                    Some("queued" | "in_progress" | "pending" | "waiting" | "requested"),
                    Some(Value::Null),
                ) => "pending",
                _ => "invalid",
            };
            checks.push(
                json!({"type":"check","name":text(&run["name"])?,"sha":run["head_sha"],
                "app":run["app"]["id"],"result":result,"verified":verified}),
            );
        }
        Ok(checks)
    }

    fn write(&self, r: &Value, allowed: &dyn Fn() -> bool) -> Result<Value> {
        let kind = text(&r["kind"])?;
        let (path, role) = match kind {
            "createRef" => {
                self.transfer(r, allowed)?;
                ("/git/refs".to_owned(), "publisher")
            }
            "createPR" => ("/pulls".to_owned(), "publisher"),
            "publishStatus" => (format!("/statuses/{}", oid(&r["sha"])?), "verifier"),
            "merge" => (format!("/pulls/{}/merge", id(&r["pr"])?), "merger"),
            _ => bail!("OPERATION"),
        };
        let result = self.request(&path, role, &r["body"], r, allowed)?;
        let mut response = json!({"code":result.code,"retryAfter":result.retry});
        if kind == "merge" && !result.data["sha"].is_null() {
            response["sha"] = result.data["sha"].clone();
        }
        if kind == "createPR" && !result.data["number"].is_null() {
            response["pr"] = result.data["number"].clone();
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::github::{
        Github, STATUS,
        fixtures::{advance, fixture},
    };
    use reqwest::blocking::Request;
    use std::{cell::RefCell, rc::Rc};

    #[cfg(feature = "typescript")]
    mod qualification;

    struct Model {
        state: RefCell<Value>,
        calls: RefCell<Vec<Value>>,
        grants: RefCell<Vec<Value>>,
    }

    impl Broker for Rc<Model> {
        fn authorize(&self, scope: &Value) -> Result<Value> {
            self.grants.borrow_mut().push(scope.clone());
            let settings = self.state.borrow();
            let hash = if settings["wrong_scope"] == true {
                digest(&Value::Null)
            } else {
                digest(scope)
            };
            Ok(json!({"scopeDigest":hash,"token":scope["role"],"expiresAt":now()?+120}))
        }

        fn attest(&self, facts: &Value) -> Result<Value> {
            let mut result = json!({"factsDigest":digest(facts),"expiresAt":now()?+120,"authorized":true,
                "rolesSeparated":true,"noBypass":true,"fixedProtection":true,"fixedTarget":true,
                "exclusiveMerger":true,"fixedChecks":true,"isolatedCI":true,"publicSummary":true,
                "reviews":true,"conversations":true,"extraRules":true});
            if let Some(key) = self.state.borrow()["deny"].as_str() {
                result[key] = json!(false);
            }
            if self.state.borrow()["expired"] == true {
                result["expiresAt"] = json!(now()?);
            }
            Ok(result)
        }

        fn verify_run(&self, _: u64, _: &str, run: &Value) -> Result<bool> {
            Ok(run["verified"] == true)
        }
    }

    impl Model {
        fn ci(&self, target: &str, status: &str, conclusion: Option<&str>) {
            let mut state = self.state.borrow_mut();
            state["rules"] = json!([{"type":"required_status_checks","parameters":{
                "required_status_checks":[{"context":"build","integration_id":28}]}}]);
            state["runs_at"] = state[target].clone();
            state["runs"] = json!([{"name":"build","app":{"id":28},"verified":true,
                "head_sha":state[target],"status":status,"conclusion":conclusion}]);
        }

        fn new(order: &Value, config: &Value) -> Rc<Self> {
            let state = json!({"base":order["base"],"app":config["app"],"rules":[],
                "refs":{"main":order["base"]},"pulls":[],"statuses":[],"paginate":true});
            Rc::new(Self {
                state: RefCell::new(state),
                calls: RefCell::default(),
                grants: RefCell::default(),
            })
        }

        fn freeze(&self, dir: &Path, candidate: &Value) -> Result<()> {
            let mut data = self.state.borrow_mut();
            let base = oid(&data["base"])?;
            let head = oid(&candidate["head"])?;
            let tree = oid(&candidate["tree"])?;
            let commit = |message| {
                git(
                    dir,
                    &["commit-tree", tree, "-p", base, "-p", head, "-m", message],
                    None,
                )
            };
            let blob = git(dir, &["rev-parse", &format!("{head}:src/pager.ts")], None)?;
            let preview = commit("preview")?;
            let merge = commit("merge")?;
            data["head"] = json!(head);
            data["tree"] = json!(tree);
            data["blob"] = json!(blob.trim());
            data["preview"] = json!(preview.trim());
            data["merge"] = json!(merge.trim());
            Ok(())
        }

        fn respond(&self, request: Request) -> Result<Reply> {
            let url = request.url();
            assert_eq!(url.origin().ascii_serialization(), "https://api.github.com");
            assert_eq!(request.headers()["X-GitHub-Api-Version"], "2026-03-10");
            let path = url.path().strip_prefix("/repos/test/swdf").unwrap();
            let method = request.method().as_str();
            let auth = request.headers()["Authorization"].to_str()?;
            let body = request
                .body()
                .and_then(|b| b.as_bytes())
                .map(serde_json::from_slice::<Value>)
                .transpose()?
                .unwrap_or_default();
            let grants = self.grants.borrow();
            let scope = grants.last().unwrap();
            assert_eq!(scope["method"], method);
            assert_eq!(scope["bodyDigest"], digest(&body));
            assert_eq!(scope["name"], "test/swdf");
            assert_eq!(scope["repo"], 101);
            assert_eq!(
                scope["path"],
                url.as_str().strip_prefix("https://api.github.com").unwrap()
            );
            if method == "GET" {
                assert_eq!(auth, "Bearer reader");
                assert!(scope["operationDigest"].is_null())
            } else {
                assert!(scope["operationDigest"].is_string());
                self.calls
                    .borrow_mut()
                    .push(json!({"auth":auth,"method":method,"path":path,"body":body}));
            }
            let mut data = self.state.borrow_mut();
            let mut code = if method == "POST" { 201 } else { 200 };
            let mut retry = 0;
            let mut next = false;
            let result = match (method, path) {
                ("GET", "") => {
                    json!({"id":101,"full_name":"test/swdf","fork":false,"allow_merge_commit":true})
                }
                ("GET", "/branches/main/protection") => json!({
                    "required_pull_request_reviews":{},"enforce_admins":{"enabled":true},
                    "allow_force_pushes":{"enabled":false},"allow_deletions":{"enabled":false},
                    "required_linear_history":{"enabled":false},
                    "required_status_checks":{"strict":true,"checks":[{"context":STATUS,"app_id":data["app"]}]}
                }),
                ("GET", "/rules/branches/main") => data["rules"].clone(),
                ("GET", "/pulls") => {
                    if data["paginate"] == true && url.query().unwrap().ends_with("&page=1") {
                        next = true;
                        json!([{"number":99,"head":{"ref":"unrelated"}}])
                    } else {
                        data["pulls"].clone()
                    }
                }
                ("GET", "/commits") => json!([]),
                ("GET", "/pulls/8") => {
                    if data["read_error"] == true {
                        code = 503;
                        retry = 200;
                        Value::Null
                    } else {
                        let mut current = data["pulls"][0].clone();
                        if data["changed_head"] == true {
                            current["head"]["sha"] = json!("f".repeat(40))
                        }
                        current
                    }
                }
                ("GET", name) if name.starts_with("/git/ref/heads/") => {
                    let branch = name.strip_prefix("/git/ref/heads/").unwrap();
                    let sha = &data["refs"][branch];
                    if sha.is_null() {
                        code = 404;
                        Value::Null
                    } else {
                        json!({"ref":format!("refs/heads/{branch}"),"object":{"type":"commit","sha":sha}})
                    }
                }
                ("GET", name) if name.starts_with("/git/commits/") => {
                    let sha = name.trim_start_matches("/git/commits/");
                    let mut parents = vec![json!({"sha":data["base"]})];
                    if sha != data["head"] {
                        parents.push(json!({"sha":data["head"]}));
                    }
                    json!({"sha":sha,"tree":{"sha":data["tree"]},"parents":parents})
                }
                ("GET", name) if name.ends_with("/statuses") => {
                    let sha = data.get("statuses_at").unwrap_or(&data["head"]);
                    if name == format!("/commits/{}/statuses", text(sha)?) {
                        data["statuses"].clone()
                    } else {
                        json!([])
                    }
                }
                ("GET", name) if name.ends_with("/check-runs") => {
                    let runs = if data["runs_at"]
                        .as_str()
                        .is_some_and(|sha| name == format!("/commits/{sha}/check-runs"))
                    {
                        data["runs"].as_array().unwrap().as_slice()
                    } else {
                        &[]
                    };
                    json!({"total_count":runs.len(),"check_runs":runs})
                }
                ("POST", "/git/blobs") => json!({"sha":data["blob"]}),
                ("POST", "/git/trees") => {
                    if data["redirect"] == true {
                        code = 307;
                        Value::Null
                    } else if data["bad_tree"] == true {
                        json!({"sha":"0".repeat(40)})
                    } else {
                        json!({"sha":data["tree"]})
                    }
                }
                ("POST", "/git/commits") => json!({"sha":data["head"]}),
                ("POST", "/git/refs") => {
                    let name = text(&body["ref"])?.strip_prefix("refs/heads/").unwrap();
                    data["refs"][name] = body["sha"].clone();
                    body
                }
                ("POST", "/pulls") => {
                    let pull = json!({"number":8,"user":{"id":18},"body":body["body"],"draft":false,"merged":false,
                        "state":"open","auto_merge":null,"mergeable":true,"mergeable_state":"clean","merge_commit_sha":data["preview"],
                        "head":{"ref":body["head"],"sha":data["head"],"repo":{"id":101}},
                        "base":{"ref":body["base"],"sha":data["base"],"repo":{"id":101}}});
                    data["pulls"] = json!([pull]);
                    pull
                }
                ("POST", name) if name.starts_with("/statuses/") => {
                    let mut status = body;
                    status["creator"] = json!({"id":20,"type":"Bot"});
                    data["statuses_at"] = json!(name.trim_start_matches("/statuses/"));
                    data["statuses"] = json!([status]);
                    status
                }
                ("PUT", "/pulls/8/merge") => {
                    if data["decline"] == true {
                        code = 405;
                        Value::Null
                    } else {
                        let merge = data["merge"].clone();
                        data["pulls"][0]["state"] = json!("closed");
                        data["pulls"][0]["merged"] = json!(true);
                        data["pulls"][0]["merged_by"] = json!({"id":19});
                        data["pulls"][0]["merge_commit_sha"] = json!(merge);
                        data["refs"]["main"] = json!(merge);
                        json!({"sha":merge,"merged":true})
                    }
                }
                _ => panic!("unplanned call {method} {path}"),
            };
            Ok(Reply {
                code,
                data: result,
                retry,
                next,
            })
        }
    }

    fn setup(dir: &Path) -> Result<(Value, Rest, Rc<Model>)> {
        let ctx = fixture(dir)?;
        let config = json!({"repo":101,"app":ctx["plan"]["app"],"target":"main","mode":"qualification","testRepository":true,
            "github":{"name":"test/swdf","publisher":18,"merger":19,"statusActor":20}});
        let model = Model::new(&ctx["order"], &config);
        model.freeze(dir, &ctx["candidate"])?;
        let mut rest = Rest::new(dir, &config, Box::new(model.clone()))?;
        let http = model.clone();
        rest.transport = Some(Box::new(move |request| http.respond(request)));
        assert!(rest.identifies(&config));
        let mut wrong = config;
        wrong["github"]["statusActor"] = json!(99);
        assert!(!rest.identifies(&wrong));
        Ok((ctx, rest, model))
    }

    #[test]
    fn a08_a12_exact_git_transfer_and_authenticated_merge_via_http_double() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        rest.admit(&ctx["order"])?;
        let request = advance(&rest, &mut ctx, "merge")?;
        let calls = model.calls.borrow();
        let head = text(&ctx["candidate"]["head"])?;
        assert_eq!(
            calls
                .iter()
                .map(|c| text(&c["path"]).unwrap())
                .collect::<Vec<_>>(),
            [
                "/git/blobs",
                "/git/trees",
                "/git/commits",
                "/git/refs",
                "/pulls",
                &format!("/statuses/{head}"),
                "/pulls/8/merge"
            ]
        );
        assert!(
            calls[..5]
                .iter()
                .all(|c| c["auth"] == "Bearer publisher" && c["method"] == "POST")
        );
        assert_eq!(calls[5]["auth"], "Bearer verifier");
        assert_eq!(calls[6]["auth"], "Bearer merger");
        assert_eq!(calls[6]["method"], "PUT");
        assert_eq!(
            STANDARD.decode(text(&calls[0]["body"]["content"])?)?,
            b"const next = false;\n"
        );
        assert_eq!(
            calls[1]["body"]["tree"][0]["sha"],
            model.state.borrow()["blob"]
        );
        assert_eq!(calls[2]["body"]["parents"], json!([ctx["order"]["base"]]));
        let commit = git(dir.path(), &["cat-file", "commit", head], None)?;
        assert_eq!(
            calls[2]["body"]["message"],
            commit.split_once("\n\n").unwrap().1
        );
        assert_eq!(calls[3]["body"]["ref"], "refs/heads/swdf/101/PAGER-17");
        let body = text(&calls[4]["body"]["body"])?;
        assert!(!body.contains("last-twenty"));
        assert!(body.contains("private-AC-1 → "));
        assert_eq!(calls[5]["body"]["context"], STATUS);
        assert_eq!(calls[6]["body"], json!({"sha":head,"merge_method":"merge"}));
        assert_eq!(
            rest.observe(&request, &Value::Null)?["merge"],
            model.state.borrow()["merge"]
        );
        assert!(rest.send(&request, &|_| true).is_err());
        model.state.borrow_mut()["read_error"] = json!(true);
        assert_eq!(
            rest.observe(&request, &Value::Null)?,
            json!({"state":"UNKNOWN","reason":"READ_FAILED","retryAfter":200})
        );
        Ok(())
    }

    #[test]
    fn a49_waiting_requires_explicit_progress_trusted_checks_and_delegation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        advance(&rest, &mut ctx, "createPR")?;
        model.ci("head", "in_progress", None);
        assert!(rest.prepare("publishStatus", &ctx).is_err());
        ctx["approvalSource"] = json!("delegation");
        let prepared = rest.prepare("publishStatus", &ctx)?;
        assert!(prepared["request"].is_null());
        assert_eq!(prepared["wait"]["reason"], "CHECKS");
        let mut resuming = ctx.clone();
        resuming["ciWait"] = prepared["wait"].clone();
        model.state.borrow_mut()["rules"] = json!([]);
        assert!(rest.prepare("publishStatus", &resuming).is_err());
        model.ci("head", "queued", None);
        {
            let mut state = model.state.borrow_mut();
            state["rules"][0]["parameters"]["required_status_checks"]
                .as_array_mut()
                .unwrap()
                .push(json!({"context":"lint","integration_id":28}));
            let mut failed = state["runs"][0].clone();
            failed["name"] = json!("lint");
            failed["status"] = json!("completed");
            failed["conclusion"] = json!("failure");
            state["runs"].as_array_mut().unwrap().push(failed);
        }
        assert!(rest.prepare("publishStatus", &ctx).is_err());
        for (state, conclusion) in [
            ("unexpected", None),
            ("completed", None),
            ("completed", Some("pending")),
            ("completed", Some("skipped")),
            ("completed", Some("neutral")),
            ("in_progress", Some("failure")),
        ] {
            model.ci("head", state, conclusion);
            assert!(rest.prepare("publishStatus", &ctx).is_err());
        }
        model.ci("head", "queued", None);
        let run = model.state.borrow()["runs"][0].clone();
        for rows in [json!([]), json!([run, run])] {
            model.state.borrow_mut()["runs"] = rows;
            assert!(rest.prepare("publishStatus", &ctx).is_err());
        }
        for (field, value) in [
            ("verified", json!(false)),
            ("head_sha", json!("f".repeat(40))),
            ("app", json!({"id":29})),
        ] {
            model.ci("head", "queued", None);
            model.state.borrow_mut()["runs"][0][field] = value;
            assert!(rest.prepare("publishStatus", &ctx).is_err());
        }
        model.ci("head", "completed", Some("success"));
        model.state.borrow_mut()["pulls"][0]["mergeable_state"] = json!("unknown");
        model.state.borrow_mut()["pulls"][0]
            .as_object_mut()
            .unwrap()
            .remove("mergeable");
        assert!(rest.prepare("publishStatus", &ctx).is_err());
        model.state.borrow_mut()["pulls"][0]["mergeable"] = json!(false);
        assert!(rest.prepare("publishStatus", &ctx).is_err());
        model.state.borrow_mut()["pulls"][0]["mergeable"] = Value::Null;
        model.state.borrow_mut()["deny"] = json!("fixedProtection");
        assert!(rest.prepare("publishStatus", &ctx).is_err());
        assert_eq!(model.calls.borrow().len(), 5);
        Ok(())
    }

    #[test]
    fn a08_invalid_rules_issuers_or_ambiguous_status_block_the_put() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        model.state.borrow_mut()["rules"] = json!([{"type":"merge_queue"}]);
        assert_eq!(
            rest.prepare("createRef", &ctx).unwrap_err().to_string(),
            "PROTECTION"
        );
        model.state.borrow_mut()["rules"] = json!([]);
        model.state.borrow_mut()["expired"] = json!(true);
        assert_eq!(
            rest.prepare("createRef", &ctx).unwrap_err().to_string(),
            "PROTECTION"
        );
        model.state.borrow_mut()["expired"] = json!(false);
        advance(&rest, &mut ctx, "publishStatus")?;
        model.state.borrow_mut()["deny"] = json!("reviews");
        assert_eq!(
            rest.prepare("merge", &ctx).unwrap_err().to_string(),
            "PROTECTION"
        );
        model.state.borrow_mut()["deny"] = Value::Null;
        let status = model.state.borrow()["statuses"][0].clone();
        model.state.borrow_mut()["statuses"] = json!([status, status]);
        assert_eq!(
            rest.prepare("merge", &ctx).unwrap_err().to_string(),
            "CHECKS"
        );
        model.state.borrow_mut()["statuses"] = json!([status]);
        model.state.borrow_mut()["statuses"][0]["creator"]["id"] = json!(21);
        assert_eq!(
            rest.prepare("merge", &ctx).unwrap_err().to_string(),
            "CHECKS"
        );
        assert_eq!(model.calls.borrow().len(), 6);
        Ok(())
    }

    #[test]
    fn a13_pr_list_and_detail_must_identify_the_same_head() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        let request = advance(&rest, &mut ctx, "createPR")?;
        model.state.borrow_mut()["changed_head"] = json!(true);
        assert_eq!(rest.observe(&request, &Value::Null)?["state"], "INCIDENT");
        assert!(!rest.closed(&request, 8)?);
        Ok(())
    }

    #[test]
    fn a14_a21_cancellation_after_each_authorization_stops_before_http_dispatch() -> Result<()> {
        for (position, route) in [
            "/git/blobs",
            "/git/trees",
            "/git/commits",
            "/git/refs",
            "/pulls",
            "/statuses/",
            "/pulls/8/merge",
        ]
        .iter()
        .enumerate()
        {
            let dir = tempfile::tempdir()?;
            let (mut ctx, rest, model) = setup(dir.path())?;
            let kind = match position {
                0..=3 => "createRef",
                4 => {
                    advance(&rest, &mut ctx, "createRef")?;
                    "createPR"
                }
                5 => {
                    advance(&rest, &mut ctx, "createPR")?;
                    "publishStatus"
                }
                _ => {
                    advance(&rest, &mut ctx, "publishStatus")?;
                    "merge"
                }
            };
            let prepared = rest.prepare(kind, &ctx)?;
            let request = &prepared["request"];
            let allowed = |expiry| {
                assert_eq!(prepared["expiresAt"], expiry);
                let grants = model.grants.borrow();
                let scope = grants.last().unwrap();
                assert_eq!(scope["operationDigest"], digest(request));
                !text(&scope["path"])
                    .unwrap()
                    .starts_with(&format!("/repos/test/swdf{route}"))
            };
            assert_eq!(
                rest.send(request, &allowed).unwrap_err().to_string(),
                "DISPATCH_STOPPED"
            );
            assert_eq!(model.calls.borrow().len(), position);
            assert_eq!(rest.observe(request, &Value::Null)?["state"], "UNKNOWN");
            assert_eq!(
                rest.send(request, &|_| true).unwrap_err().to_string(),
                "NOT_PREPARED"
            );
        }
        Ok(())
    }

    #[test]
    fn a14_unbound_authorization_redirect_or_replaced_tree_stops_transfer() -> Result<()> {
        for (fault, reason, count) in [
            ("wrong_scope", "NO_GRANT", 0),
            ("redirect", "TRANSFER", 2),
            ("bad_tree", "TRANSFER", 2),
        ] {
            let dir = tempfile::tempdir()?;
            let (ctx, rest, model) = setup(dir.path())?;
            let prepared = rest.prepare("createRef", &ctx)?;
            model.state.borrow_mut()[fault] = json!(true);
            assert_eq!(
                rest.send(&prepared["request"], &|_| true)
                    .unwrap_err()
                    .to_string(),
                reason
            );
            assert_eq!(model.calls.borrow().len(), count);
        }
        Ok(())
    }

    #[test]
    fn a26_the_two_doubles_report_a_real_difference_in_the_conflict_reason() -> Result<()> {
        use crate::github_local::Local;
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        let mut local_ctx = ctx.clone();
        let config = json!({"repo":101,"app":ctx["plan"]["app"],"target":"main","mode":"local"});
        let local = Local::new(dir.path(), &config, &dir.path().join("test.sqlite"))?;
        advance(&local, &mut local_ctx, "publishStatus")?;
        advance(&rest, &mut ctx, "publishStatus")?;
        let local_op = local.prepare("merge", &local_ctx)?;
        let api_op = rest.prepare("merge", &ctx)?;
        let changed = format!("refs/heads/{}", text(&local_op["request"]["branch"])?);
        git(
            dir.path(),
            &["update-ref", &changed, text(&ctx["order"]["base"])?],
            None,
        )?;
        model.state.borrow_mut()["decline"] = json!(true);
        let observe = |service: &dyn Github, op: &Value, merger: Value| -> Result<Value> {
            let request = &op["request"];
            assert_eq!(request["merger"], merger);
            assert_eq!(request["body"]["merge_method"], "merge");
            let response = service.send(request, &|_| true)?;
            let result = service.observe(request, &response)?;
            Ok(
                json!({"sha":request["body"]["sha"],"issuer":"merge","permission":"contents:write",
                "reason":result["reason"],"applied":result["state"]=="APPLIED","readback":result["state"]}),
            )
        };
        let left = observe(&local, &local_op, json!("local-merger"))?;
        let right = observe(&rest, &api_op, json!(19))?;
        assert_eq!(left["reason"], "HTTP_409");
        assert_eq!(right["reason"], "HTTP_405");
        assert_eq!(
            crate::call(
                "compareService",
                &[left.clone(), right.clone(), json!(true)]
            )?,
            "DEGRADED"
        );
        assert_eq!(
            crate::call("compareService", &[left, right, json!(false)])?,
            "UNKNOWN"
        );
        assert_eq!(model.state.borrow()["refs"]["main"], ctx["order"]["base"]);
        assert_eq!(local.ref_sha("main")?.unwrap(), ctx["order"]["base"]);
        Ok(())
    }

    #[test]
    fn a12_a13_unknown_issuer_or_tree_cannot_be_accepted_on_a_positive_response() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (mut ctx, rest, model) = setup(dir.path())?;
        let request = advance(&rest, &mut ctx, "merge")?;
        let response = json!({"code":200,"sha":model.state.borrow()["merge"]});
        model.state.borrow_mut()["pulls"][0]["merged_by"]["id"] = json!(18);
        let foreign = rest.observe(&request, &response)?;
        assert_eq!(foreign["state"], "INCIDENT");
        assert_eq!(foreign["reason"], "MERGE_IDENTITY");
        model.state.borrow_mut()["pulls"][0]["merged_by"]["id"] = json!(19);
        model.state.borrow_mut()["tree"] = json!("9".repeat(40));
        let wrong = rest.observe(&request, &response)?;
        assert_eq!(wrong["state"], "INCIDENT");
        assert_eq!(wrong["reason"], "MERGE_COMMIT");
        assert_eq!(wrong["expected"]["tree"], request["tree"]);
        assert_eq!(wrong["actual"]["tree"], "9".repeat(40));
        Ok(())
    }
}
