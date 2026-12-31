use crate::{candidate_git::git, digest, order};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::{SystemTime, UNIX_EPOCH},
};

pub trait Github {
    fn identifies(&self, config: &Value) -> bool;
    fn target_head(&self, _order: &Value) -> Result<String> {
        bail!("TARGET_EVIDENCE")
    }
    fn admit(&self, order: &Value) -> Result<()>;
    fn prepare(&self, kind: &str, context: &Value) -> Result<Value>;
    fn send(&self, request: &Value, can_dispatch: &dyn Fn(u64) -> bool) -> Result<Value>;
    fn observe(&self, request: &Value, response: &Value) -> Result<Value>;
    fn closed(&self, request: &Value, pr: u64) -> Result<bool>;
}

pub(crate) const STATUS: &str = "swdf/verified-v1";
pub(crate) const MAX_ID: u64 = 9_007_199_254_740_991;

pub(crate) fn id(v: &Value) -> Result<u64> {
    v.as_u64()
        .filter(|i| (1..=MAX_ID).contains(i))
        .context("ID")
}

pub(crate) fn text(v: &Value) -> Result<&str> {
    v.as_str().filter(|s| !s.is_empty()).context("FORMAT")
}

pub(crate) fn oid(v: &Value) -> Result<&str> {
    hex(v, 40).context("SHA")
}

fn hex(v: &Value, len: usize) -> Option<&str> {
    v.as_str().filter(|s| {
        s.len() == len
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub(crate) fn now() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

pub(crate) fn local_commit(dir: &Path, sha: &str) -> Result<Value> {
    let data = git(
        dir,
        &["show", "--no-patch", "--format=%H %T %P", sha, "--"],
        None,
    )?;
    let mut ids = data.split_ascii_whitespace();
    ensure!(ids.next() == Some(sha), "GIT");
    Ok(json!({"tree":ids.next().context("GIT")?, "parents":ids.collect::<Vec<_>>()}))
}

fn preview_tree<'a>(commit: &'a Value, base: &str, head: &str) -> Result<&'a str> {
    ensure!(commit["parents"] == json!([base, head]), "TEST_MERGE");
    oid(&commit["tree"]).context("TEST_MERGE")
}

pub fn inspect_merge(dir: &Path, base: &str, head: &str, merge: &str) -> Result<Value> {
    for sha in [base, head, merge] {
        oid(&json!(sha))?;
    }
    let preview = local_commit(dir, merge)?;
    let merged_tree = preview_tree(&preview, base, head)?;
    let candidate = local_commit(dir, head)?;
    let parent = crate::call(
        "checkParent",
        &[
            json!({"base":base}),
            json!({"head":head, "parents":candidate["parents"]}),
        ],
    )?;
    ensure!(parent.is_null(), "PARENT");
    let tree = oid(&candidate["tree"])?;
    ensure!(merged_tree == tree, "TEST_MERGE");
    Ok(json!({"base":base, "head":head, "merge":merge, "tree":tree}))
}

pub(crate) struct Repository {
    pub dir: PathBuf,
    pub identity: Value,
    mode: String,
    prepared: RefCell<HashMap<String, u64>>,
}

impl Repository {
    pub fn new(dir: &Path, config: &Value, actors: &Value) -> Result<Self> {
        let identity = json!({
            "repo":id(&config["repo"])?, "target":text(&config["target"])?, "app":id(&config["app"])?,
            "name":actors["name"],"publisher":actors["publisher"],"merger":actors["merger"],
            "statusActor":actors["statusActor"]
        });
        Ok(Self {
            dir: dir.to_owned(),
            identity,
            mode: text(&config["mode"])?.to_owned(),
            prepared: RefCell::new(HashMap::new()),
        })
    }
    fn matches(&self, order: &Value) -> bool {
        ["repo", "target"]
            .iter()
            .all(|key| order[*key] == self.identity[*key])
    }
    fn same_identity(&self, request: &Value) -> bool {
        self.identity
            .as_object()
            .is_some_and(|fields| fields.iter().all(|(k, v)| &request[k] == v))
    }
}

pub(crate) trait Remote {
    fn repository(&self) -> &Repository;
    fn identity(&self) -> Result<()>;
    fn policy(&self, request: &Value) -> Result<Value>;
    fn ref_sha(&self, name: &str) -> Result<Option<String>>;
    fn commit(&self, sha: &str) -> Result<Value>;
    fn in_history(&self, sha: &str, marker: &str) -> Result<bool>;
    fn contains(&self, tip: &str, merge: &str) -> Result<bool>;
    fn pulls(&self, branch: &str, marker: &str) -> Result<Vec<Value>>;
    fn pull(&self, number: u64) -> Result<Value>;
    fn checks(&self, sha: &str) -> Result<Vec<Value>>;
    fn write(&self, request: &Value, allowed: &dyn Fn() -> bool) -> Result<Value>;
}

fn names(order: &Value) -> Result<(String, String)> {
    let key = format!("{}/{}", id(&order["repo"])?, text(&order["workId"])?);
    Ok((format!("swdf/{key}"), format!("SWDF-Key: {key}")))
}

fn pull_body(ctx: &Value, marker: &str) -> Result<String> {
    static PRIVATE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]").unwrap());
    let clean = |s: &str| PRIVATE.replace_all(s, " ").replace('@', "＠");
    let (order, candidate) = (&ctx["order"], &ctx["candidate"]);
    let modified = candidate["modified"]
        .as_array()
        .context("SCOPE")?
        .iter()
        .map(text)
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !modified.is_empty()
            && modified.iter().all(|s| order["files"]
                .as_array()
                .is_some_and(|files| files.iter().any(|f| f == s))),
        "SCOPE"
    );
    let mut lines = vec![
        marker.to_owned(),
        format!("SWDF-Digest: {}", digest(order)),
        format!("目的　{}", clean(text(&order["goal"])?)),
        format!("対象外　{}", clean(text(&order["nonGoals"])?)),
        format!("変更したファイル　{}", modified.join(", ")),
        format!("候補　{}", oid(&candidate["head"])?),
    ];
    let reports = ctx["proof"]["reports"].as_array().context("EVIDENCE")?;
    for criterion in order["criteria"].as_array().context("EVIDENCE")? {
        for scope in ["public", "private"] {
            let suite = format!("{scope}-{}", text(&criterion["id"])?);
            let mut entries = reports.iter().filter(|r| r["id"] == suite);
            let report = entries.next().context("EVIDENCE")?;
            ensure!(entries.next().is_none(), "EVIDENCE");
            let artifact = hex(&report["artifact"], 64).context("EVIDENCE")?;
            lines.push(format!("{suite} → {artifact}"));
        }
    }
    lines.push("承認済みの検査計画の範囲で検証。デプロイは対象外。".to_owned());
    Ok(format!("    {}", lines.join("\n    ")))
}

fn matches_pull(p: &Value, r: &Value) -> bool {
    p["creator"] == r["publisher"]
        && p["repo"] == r["repo"]
        && p["headRepo"] == r["repo"]
        && p["branch"] == r["branch"]
        && p["target"] == r["target"]
        && p["head"] == r["head"]
        && p["body"] == r["pullBody"]
        && id(&p["number"]).is_ok()
        && (r["pr"].is_null() || p["number"] == r["pr"])
}

fn matches_status(row: &Value, r: &Value) -> bool {
    row["type"] == "status"
        && row["name"] == STATUS
        && row["app"] == r["app"]
        && row["sha"] == r["sha"]
        && row["result"] == "success"
        && row["description"] == r["description"]
}

fn named<'a>(rows: &'a [Value], name: &str) -> Vec<&'a Value> {
    let lower = name.to_lowercase();
    rows.iter()
        .filter(|r| {
            r["name"]
                .as_str()
                .is_some_and(|s| s.to_lowercase() == lower)
        })
        .collect()
}

fn required<'a>(policy: &'a Value, app: &Value) -> Result<&'a [Value]> {
    ensure!(
        [
            "strict",
            "pullRequired",
            "mergeCommit",
            "noBypass",
            "noForce",
            "noDeletion",
            "noQueue",
            "locked"
        ]
        .iter()
        .all(|k| policy[*k] == true),
        "PROTECTION"
    );
    let checks = policy["required"].as_array().context("PROTECTION")?;
    let mut names = HashSet::new();
    ensure!(
        checks.iter().all(|c| id(&c["app"]).is_ok()
            && text(&c["name"]).is_ok_and(|s| names.insert(s.to_lowercase())))
            && checks
                .iter()
                .any(|c| c["name"] == STATUS && c["app"] == *app),
        "PROTECTION"
    );
    Ok(checks)
}

fn checks_pending(required: &[Value], checks: &[Value], request: &Value) -> Result<bool> {
    let mut pending = false;
    for s in required {
        let name = text(&s["name"])?;
        let rows = named(checks, name);
        if name == STATUS && request["kind"] == "publishStatus" {
            ensure!(rows.is_empty(), "EXISTING_STATUS");
            continue;
        }
        let [row] = rows.as_slice() else {
            bail!("CHECKS")
        };
        if name == STATUS {
            ensure!(matches_status(row, request), "CHECKS");
            continue;
        }
        ensure!(
            row["name"] == name
                && row["app"] == s["app"]
                && row["sha"] == request["sha"]
                && row["verified"] == true,
            "CHECKS"
        );
        match row["result"].as_str() {
            Some("success") => {}
            Some("pending") => pending = true,
            _ => bail!("CHECKS"),
        }
    }
    Ok(pending)
}

fn prepare(remote: &impl Remote, kind: &str, ctx: &Value) -> Result<Value> {
    let repo = remote.repository();
    let (order, plan, candidate) = (&ctx["order"], &ctx["plan"], &ctx["candidate"]);
    ensure!(
        order::parse(&order.to_string()).is_some()
            && repo.matches(order)
            && plan["app"] == repo.identity["app"]
            && plan["orderDigest"] == digest(order),
        "REF"
    );
    let (branch, marker) = names(order)?;
    let head = oid(&candidate["head"])?;
    let tree = oid(&candidate["tree"])?;
    let base = oid(&order["base"])?;
    let target = text(&order["target"])?;
    let receipt = hex(&ctx["receiptDigest"], 64).context("REF")?;
    let mut request = repo.identity.clone();
    let body = pull_body(ctx, &marker)?;
    for (k, v) in [
        ("kind", json!(kind)),
        ("base", json!(base)),
        ("workId", order["workId"].clone()),
        ("head", json!(head)),
        ("tree", json!(tree)),
        ("branch", json!(branch)),
        ("marker", json!(marker)),
        ("modified", candidate["modified"].clone()),
        ("pullBody", json!(body)),
        ("description", json!(format!("SWDF {receipt}"))),
    ] {
        request[k] = v;
    }
    remote.identity()?;
    ensure!(remote.ref_sha(target)?.as_deref() == Some(base), "REF");
    let fresh = kind == "createRef";
    ensure!(
        remote.ref_sha(&branch)?.as_deref() == (!fresh).then_some(head),
        "REF"
    );
    let commit = if fresh {
        local_commit(&repo.dir, head)?
    } else {
        remote.commit(head)?
    };
    ensure!(
        commit["tree"] == tree && commit["parents"] == json!([base]),
        "PARENT"
    );
    let pulls = remote.pulls(&branch, &marker)?;
    let mut live = json!({"repo":order["repo"],"target":target,"base":base,"head":head,"tree":tree,
        "strict":true,"protected":true});
    let previous = &ctx["ciWait"];
    let delegated = ctx["approvalSource"] == "delegation";
    let pull = if fresh || kind == "createPR" {
        ensure!(pulls.is_empty(), "EXISTING_WORK");
        Value::Null
    } else {
        let pr = id(&candidate["pr"]).context("PR")?;
        ensure!(pulls.len() == 1 && pulls[0]["number"] == pr, "PR");
        request["pr"] = json!(pr);
        let pull = remote.pull(pr)?;
        ensure!(
            matches_pull(&pull, &request)
                && pull["base"] == base
                && pull["open"] == true
                && pull["draft"] == false
                && pull["merged"] == false
                && pull["auto"] == false
                && (pull["mergeable"] == true || (delegated && pull["computing"] == true)),
            "INELIGIBLE"
        );
        ensure!(
            previous["preview"].is_null() || previous["preview"] == pull["preview"],
            "STATUS_TARGET"
        );
        live["pr"] = json!(pr);
        pull
    };
    let computing = pull["computing"] == true;
    let mut checks = Vec::new();
    if !pull.is_null() && !computing {
        let preview = oid(&pull["preview"]).context("TEST_MERGE")?;
        ensure!(
            preview_tree(&remote.commit(preview)?, base, head)? == tree,
            "TEST_MERGE"
        );
        checks = remote.checks(preview)?;
        let sha = if checks.is_empty() {
            checks = remote.checks(head)?;
            head
        } else {
            preview
        };
        request["sha"] = json!(sha);
        ensure!(
            previous["sha"].is_null() || previous["sha"] == sha,
            "STATUS_TARGET"
        );
        if kind == "merge" {
            ensure!(ctx["statusSha"] == sha, "STATUS_TARGET");
        }
    }
    request["body"] = match kind {
        "createRef" => json!({"ref":format!("refs/heads/{branch}"),"sha":head}),
        "createPR" => {
            json!({"head":branch,"base":target,"title":format!("SWDF {}",text(&order["workId"])?),
            "body":body,"maintainer_can_modify":false,"draft":false})
        }
        "publishStatus" => {
            json!({"context":STATUS,"state":"success","description":request["description"]})
        }
        "merge" => json!({"sha":head,"merge_method":"merge"}),
        _ => bail!("OPERATION"),
    };
    let policy = remote.policy(&request)?;
    let required = required(&policy, &plan["app"])?;
    let expiry = id(&policy["expiresAt"]).context("PROTECTION")?;
    if !pull.is_null() {
        let rules = digest(&policy["required"]);
        ensure!(
            previous.is_null() || previous["rules"] == rules,
            "PROTECTION"
        );
        if computing || checks_pending(required, &checks, &request)? {
            ensure!(delegated, "CHECKS");
            let reason = if computing { "TEST_MERGE" } else { "CHECKS" };
            let sha = request
                .get("sha")
                .or_else(|| previous.get("sha"))
                .unwrap_or(&ctx["statusSha"]);
            return Ok(
                json!({"wait":{"reason":reason,"sha":sha,"preview":pull["preview"],"rules":rules},
                "expiresAt":expiry}),
            );
        }
        live["eligible"] = pull["eligible"].clone();
    }
    if kind == "merge" {
        ensure!(live["eligible"] == true, "INELIGIBLE");
        live["app"] = plan["app"].clone();
        live["status"] = json!("success");
    }
    repo.prepared.borrow_mut().insert(digest(&request), expiry);
    Ok(json!({"request":request,"live":live,"expiresAt":expiry}))
}

fn unknown(reason: &str, retry: u64) -> Value {
    json!({"state":"UNKNOWN","reason":reason,"retryAfter":retry})
}

fn incident(reason: &str, expected: &Value, actual: &Value) -> Value {
    json!({"state":"INCIDENT","reason":reason,"expected":expected,"actual":actual})
}

fn read_back(remote: &impl Remote, r: &Value, response: &Value, retry: u64) -> Result<Value> {
    if !remote.repository().same_identity(r) {
        return Ok(unknown("IDENTITY", retry));
    }
    remote.identity()?;
    let rejected = response["code"]
        .as_u64()
        .filter(|c| matches!(c, 405 | 409 | 422));
    let missing = || match rejected {
        Some(code) => json!({"state":"REJECTED","reason":format!("HTTP_{code}")}),
        None => unknown("NO_CONFIRMATION", retry),
    };
    let mut applied = json!({"state":"APPLIED"});
    match text(&r["kind"])? {
        "createRef" => {
            let Some(head) = remote.ref_sha(text(&r["branch"])?)? else {
                return Ok(missing());
            };
            if r["head"] != head {
                return Ok(incident("REF", &r["head"], &json!(head)));
            }
        }
        "createPR" => {
            let pulls = remote.pulls(text(&r["branch"])?, text(&r["marker"])?)?;
            let Some(pull) = pulls.first() else {
                return Ok(missing());
            };
            if pulls.len() != 1
                || !matches_pull(pull, r)
                || (!response["pr"].is_null() && response["pr"] != pull["number"])
            {
                let actual: Vec<_> = pulls
                    .iter()
                    .map(|p| json!({"pr":p["number"],"head":p["head"],"target":p["target"]}))
                    .collect();
                return Ok(incident(
                    "PR",
                    &json!({"branch":r["branch"],"head":r["head"],"target":r["target"]}),
                    &json!(actual),
                ));
            }
            let pr = id(&pull["number"])?;
            let current = remote.pull(pr)?;
            if !matches_pull(&current, r) || current["number"] != pr {
                return Ok(incident(
                    "PR",
                    &json!({"pr":pr,"head":r["head"],"target":r["target"]}),
                    &json!({"pr":current["number"],"head":current["head"],"target":current["target"]}),
                ));
            }
            applied["pr"] = json!(pr);
        }
        "publishStatus" => {
            let checks = remote.checks(oid(&r["sha"])?)?;
            let statuses = named(&checks, STATUS);
            if statuses.is_empty() {
                return Ok(missing());
            }
            if statuses.len() != 1 || !matches_status(statuses[0], r) {
                let actual: Vec<_> = statuses
                    .iter()
                    .map(|s| json!({"sha":s["sha"],"app":s["app"],"result":s["result"]}))
                    .collect();
                return Ok(incident(
                    "STATUS",
                    &json!({"sha":r["sha"],"app":r["app"]}),
                    &json!(actual),
                ));
            }
        }
        "merge" => {
            let pull = remote.pull(id(&r["pr"])?)?;
            if pull["merged"] == false {
                return Ok(missing());
            }
            if pull["merged"] != true {
                return Ok(unknown("MERGE", retry));
            }
            let Ok(merge) = oid(&pull["merge"]) else {
                return Ok(unknown("MERGE_SHA", retry));
            };
            if !matches_pull(&pull, r)
                || pull["merger"] != r["merger"]
                || (!response["sha"].is_null() && response["sha"] != merge)
            {
                return Ok(incident(
                    "MERGE_IDENTITY",
                    &json!({"pr":r["pr"],"head":r["head"],"merger":r["merger"],"sha":response["sha"]}),
                    &json!({"pr":pull["number"],"head":pull["head"],"merger":pull["merger"],"sha":merge}),
                ));
            }
            let commit = remote.commit(merge)?;
            let expected = json!({"parents":[r["base"],r["head"]],"tree":r["tree"]});
            if commit != expected {
                return Ok(incident("MERGE_COMMIT", &expected, &commit));
            }
            let Some(tip) = remote.ref_sha(text(&r["target"])?)? else {
                return Ok(unknown("TIP", retry));
            };
            if !remote.contains(&tip, merge)? {
                return Ok(incident("HISTORY", &json!(merge), &json!(tip)));
            }
            applied["merge"] = json!(merge);
        }
        _ => return Ok(unknown("OPERATION", retry)),
    }
    Ok(match rejected {
        Some(code) => incident("CONTRADICTORY_RESPONSE", &json!(code), &applied),
        None => applied,
    })
}

impl<T: Remote> Github for T {
    fn identifies(&self, config: &Value) -> bool {
        let repo = self.repository();
        config["mode"] == repo.mode
            && repo.matches(config)
            && repo.identity["app"] == config["app"]
            && (repo.mode == "local"
                || ["name", "publisher", "merger", "statusActor"]
                    .iter()
                    .all(|k| config["github"][*k] == repo.identity[*k]))
    }

    fn target_head(&self, order: &Value) -> Result<String> {
        ensure!(
            order::parse(&order.to_string()).is_some() && self.repository().matches(order),
            "REF"
        );
        self.identity()?;
        self.ref_sha(text(&order["target"])?)?.context("REF")
    }

    fn admit(&self, order: &Value) -> Result<()> {
        let base = oid(&order["base"])?;
        ensure!(self.target_head(order)? == base, "REF");
        let (branch, marker) = names(order)?;
        ensure!(
            self.ref_sha(&branch)?.is_none()
                && self.pulls(&branch, &marker)?.is_empty()
                && !self.in_history(base, &marker)?,
            "EXISTING_WORK"
        );
        Ok(())
    }

    fn prepare(&self, kind: &str, context: &Value) -> Result<Value> {
        prepare(self, kind, context)
    }

    fn send(&self, request: &Value, can_dispatch: &dyn Fn(u64) -> bool) -> Result<Value> {
        let repo = self.repository();
        let expiry = repo
            .prepared
            .borrow_mut()
            .remove(&digest(request))
            .context("NOT_PREPARED")?;
        self.write(request, &|| {
            can_dispatch(expiry) && now().is_ok_and(|at| at < expiry)
        })
    }

    fn observe(&self, request: &Value, response: &Value) -> Result<Value> {
        let retry = response["retryAfter"].as_u64().unwrap_or_default();
        Ok(
            read_back(self, request, response, retry).unwrap_or_else(|error| {
                let delay = error
                    .downcast_ref::<crate::github_rest::RetryAfter>()
                    .map_or(0, |r| r.0);
                unknown("READ_FAILED", retry.max(delay))
            }),
        )
    }

    fn closed(&self, r: &Value, pr: u64) -> Result<bool> {
        if !self.repository().same_identity(r) || pr == 0 || (!r["pr"].is_null() && r["pr"] != pr) {
            return Ok(false);
        }
        self.identity()?;
        let pulls = self.pulls(text(&r["branch"])?, text(&r["marker"])?)?;
        if pulls.len() != 1 || pulls[0]["number"] != pr {
            return Ok(false);
        }
        let pull = self.pull(pr)?;
        Ok(matches_pull(&pull, r)
            && pull["number"] == pr
            && pull["closed"] == true
            && pull["merged"] == false)
    }
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;
    use crate::candidate_git::{freeze, init_fixture};

    pub fn fixture(dir: &Path) -> Result<Value> {
        let mut ctx: Value = serde_json::from_str(include_str!("../spec/example.json"))?;
        let base = init_fixture(dir, &json!({"src/pager.ts":"const next = true;\n"}))?;
        ctx["order"]["base"] = json!(base);
        let hash = digest(&ctx["order"]);
        ctx["plan"]["orderDigest"] = json!(hash);
        ctx["candidate"] = freeze(
            dir,
            &ctx["order"],
            &hash,
            1,
            &[json!({"file":"src/pager.ts","content":"const next = false;\n"})],
        )?;
        ctx["receiptDigest"] = ctx["live"]["receiptDigest"].clone();
        Ok(ctx)
    }

    pub fn advance(github: &dyn Github, ctx: &mut Value, last: &str) -> Result<Value> {
        for kind in ["createRef", "createPR", "publishStatus", "merge"] {
            let prepared = github.prepare(kind, ctx)?;
            let request = &prepared["request"];
            let response = github.send(request, &|_| true)?;
            let observation = github.observe(request, &response)?;
            assert_eq!(observation["state"], "APPLIED", "{kind}: {observation}");
            if kind == "createPR" {
                ctx["candidate"]["pr"] = observation["pr"].clone();
            }
            if kind == "publishStatus" {
                ctx["statusSha"] = request["sha"].clone();
            }
            if kind == last {
                return Ok(request.clone());
            }
        }
        bail!("OPERATION")
    }
}
