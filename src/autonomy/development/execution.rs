use super::*;

use crate::{governance::number, watch::JobPhase};
use anyhow::bail;
use serde::Deserialize;

fn record_job(job: &Value) {
    if let (Ok(phase), Some(n)) = (
        JobPhase::deserialize(&job["phase"]),
        job["attempt"].as_u64(),
    ) {
        watch::committed(phase, n as usize, job["pending"].as_str());
    }
}

pub(super) struct Run<'a> {
    pub dir: &'a Path,
    pub base: &'a str,
    pub branch: String,
    pub target: &'a Target,
    pub task: &'a dyn Change,
    pub candidate: &'a Value,
    pub permit: &'a Value,
    pub before: &'a Value,
    pub log: &'a mut File,
    pub db: &'a Ledger,
}

impl Run<'_> {
    fn save(&self, job: &Value, patch: Value, event: &str) -> Result<Value> {
        self.db
            .atomic(|| self.db.save(job, patch, event, now()?, Value::Null))
    }

    fn current(&self, at: u64) -> Result<()> {
        let p = self.permit;
        ensure!(
            p["base"] == self.base
                && p["type"] == "repository"
                && self.db.last("delegation", string(&p["scope"])?)? == *p
                && p["issuedAt"].as_u64().is_some_and(|n| n <= at)
                && p["expiresAt"].as_u64().is_some_and(|n| n > at),
            "STALE_DELEGATION"
        );
        Ok(())
    }

    fn issue(&self, job: &Value, kind: &str, event: &str) -> Result<Value> {
        self.db
            .atomic(|| {
                self.current(now()?)?;
                let key = string(&job["id"])?;
                let a = delegation::authorize(self.db, self.permit, key)?;
                let proof = self.db.get("proof", string(&job["proofRef"])?)?;
                ensure!(
                    self.db.get("approvedOrder", key)? == a["decision"]
                        && job["order"] == a["decision"]["order"]
                        && job["selectionRef"] == a["decision"]["selectionRef"]
                        && proof["head"] == job["candidate"]["head"]
                        && proof["tree"] == job["candidate"]["tree"]
                        && proof["selectionRef"] == job["selectionRef"]
                        && proof["baseline"] == job["order"]["criteria"][0]["given"]
                        && proof["orderDigest"] == digest(&job["order"])
                        && proof["measurement"] == digest(&job["measured"])
                        && job["proofRef"] == digest(&proof)
                        && job["pending"].is_null(),
                    "PROOF"
                );
                let phase = if kind == "merge" {
                    "ISSUED"
                } else {
                    "PUBLISHING"
                };
                self.save(
                    job,
                    json!({"pending":kind,"phase":phase,"issuedAt":now()?,"polls":0}),
                    event,
                )
            })
            .inspect(|issued| {
                record_job(issued);
                watch::mark(Mark::Sending, None);
            })
    }

    pub fn execute(mut self, selection: &Value, mut report: Value) -> Result<Value> {
        let scope = string(&self.permit["scope"])?.to_owned();
        let db = self.db;
        let p = self.permit;
        ensure!(
            report["selectionRef"] == digest(selection)
                && selection["base"] == self.base
                && selection["profile"] == p["profile"]
                && selection["measurement"] == digest(self.before),
            "SELECTION"
        );
        let order = &self.candidate["order"];
        ensure!(
            order["files"] == json!([self.candidate["file"]])
                && order["criteria"][0]["when"] == self.candidate["id"]
                && order["criteria"][0]["given"] == selection["measurement"],
            "ORDER"
        );
        let key = delegation::claim(
            db,
            p,
            selection,
            self.candidate,
            p["expiresAt"].as_u64().context("EXPIRED")?,
            now,
            |_, at| {
                self.current(at)?;
                ensure_observed(db, &scope, at)
            },
        )?
        .context("BUSY")?;
        let start = (|| {
            let a = delegation::authorize(db, p, &key)?;
            ensure!(
                revision(self.dir, "HEAD")? == self.base
                    && git(self.dir, &["status", "--porcelain"], None)?.is_empty(),
                "CHECKOUT"
            );
            db.atomic(|| {
                self.current(now()?)?;
                db.put("approvedOrder", &key, &a["decision"])?;
                db.put("ready", &key, &a["decision"]["selectionRef"])
            })?;
            record(
                self.log,
                "DELEGATED",
                &json!({"key":key,"delegation":digest(p),
                "selectionRef":report["selectionRef"],"orderDigest":digest(order),"reserved":a["reserved"]}),
            )?;
            let branch = self.branch.clone();
            delegation::start(
                db,
                p,
                &key,
                |order| {
                    let job = json!({"id":key,"phase":"ADMITTED","order":order,"owner":1,
                        "orderDigest":digest(order),"selectionRef":digest(selection),"branch":branch,
                        "approvalSource":"delegation","profile":p["profile"],"delegation":digest(p),
                        "attempt":0,"cost":0,"priorFailures":[]});
                    let evidence = json!({"authority":"checkout","profile":p["profile"]});
                    db.atomic(|| db.save(&Value::Null, job, "ADMIT", now()?, evidence))
                },
                |job| {
                    record_job(job);
                    product::drive(&mut self, job).map(|_| ())
                },
            )
        })();
        if let Err(error) = start {
            let current = db.load(&key)?;
            if current["pending"].is_null() && current["phase"] != "MERGED" {
                if !current.is_null() {
                    self.save(
                        &current,
                        json!({"phase":"HELD","reason":error.to_string()}),
                        "HELD",
                    )
                    .inspect(record_job)?;
                }
                if current["pr"].is_null() {
                    delegation::finish(db, &scope, &key, "HELD", now()?, |_| Ok(()))?;
                }
            }
            return Err(error);
        }
        let job = db.load(&key)?;
        let watch = self.db.last("watch", &scope)?;
        product::check_merge(&watch, &job)?;
        watch::stage(Stage::Observe);
        let after = match self.replay(&job) {
            Ok(value) => value,
            Err(error) => {
                db.atomic(|| {
                    let at = now()?;
                    db.append(
                        "follow",
                        &key,
                        &json!({"key":key,"action":"UNVERIFIED","merge":job["merge"],
                        "at":at,"reason":error.to_string()}),
                    )?;
                    delegation::finish(db, &scope, &key, "UNVERIFIED", at, |_| Ok(()))
                })?;
                return Err(error);
            }
        };
        record(self.log, "MEASURED", &after)?;
        let result = db.atomic(|| {
            let at = now()?;
            let action = follow(db, &watch, &job, &after, at)?;
            if matches!(action, "OBSERVED" | "REEVALUATE" | "UNVERIFIED") {
                delegation::finish(db, &scope, &key, action, at, |_| Ok(()))?;
            }
            Ok(action)
        })?;
        ensure!(result == "OBSERVED", "POST_MERGE_REGRESSION {result}");
        report["key"] = key.into();
        report["result"] = result.into();
        report["after"] = after;
        report["next"] = job["next"].clone();
        for field in ["head", "tree"] {
            report[field] = job["candidate"][field].clone();
        }
        for field in [
            "pr",
            "ci",
            "merge",
            "auditRef",
            "attempt",
            "proofRef",
            "delegation",
            "approvalSource",
        ] {
            report[field] = job[field].clone();
        }
        Ok(report)
    }

    fn replay(&self, job: &Value) -> Result<Value> {
        checkout(self.dir, oid(&job["merge"])?)?;
        self.task.replay(self.dir, self.candidate, self.before)
    }
}

fn scope(job: &Value) -> Result<String> {
    Ok(format!(
        "{}/{}",
        job["order"]["repo"],
        string(&job["order"]["target"])?
    ))
}

pub(super) fn ensure_observed(db: &Ledger, scope: &str, at: u64) -> Result<()> {
    let prior = db.last("watch", scope)?;
    if !prior.is_null() {
        let key = string(&prior["key"])?;
        if db.last("follow", key)?.is_null() {
            ensure!(
                at >= prior["tracking"]["deadline"].as_u64().context("DEADLINE")?,
                "PENDING_OBSERVATION"
            );
            db.append(
                "follow",
                key,
                &json!({"key":key,"merge":prior["tracking"]["merge"],"at":at,"action":"OVERDUE"}),
            )?;
            if db.last("slot", scope)?["key"] == key {
                delegation::finish(db, scope, key, "OVERDUE", at, |_| Ok(()))?;
            }
        }
    }
    Ok(())
}

fn watch(job: &Value, merge: &str, at: u64) -> Result<Value> {
    let deadline = at.checked_add(3600).context("DEADLINE")?;
    Ok(
        json!({"key":job["id"],"profile":job["profile"],"tree":job["candidate"]["tree"],
        "tracking":{"merge":merge,"confirmedAt":at,"deadline":deadline},
        "goal":{"metric":"candidate replay mismatch","unit":"failures","denominator":"full replay","period":"post-merge"},
        "observation":{"kind":"replay","minimum":1},"expected":digest(&job["measured"])}),
    )
}

fn follow(db: &Ledger, w: &Value, job: &Value, after: &Value, at: u64) -> Result<&'static str> {
    product::check_merge(w, job)?;
    let key = string(&job["id"])?;
    let evidence = digest(after);
    let id = digest(&json!([key, evidence]));
    let mut report = json!({"id":id,"key":key,"merge":job["merge"],
        "tree":job["candidate"]["tree"],"plan":digest(w),"at":at,"evidence":evidence,
        "samples":1,"failures":u64::from(w["expected"]!=evidence),
        "missed":false,"guardViolation":false,"unauthorized":false});
    for field in ["metric", "unit", "denominator", "period"] {
        report[field] = w["goal"][field].clone();
    }
    let row = product::classify(w, &report)?.context("OBSERVATION")?;
    let action = product::outcome(w, &row, false, at);
    db.atomic(|| {
        ensure!(
            db.current(job)? && db.last("watch", &scope(job)?)? == *w,
            "STALE_WORKER"
        );
        db.put("outcome", &id, &json!({"report":row,"after":after}))?;
        db.append(
            "follow",
            key,
            &json!({"action":action,"key":key,"merge":job["merge"],
            "profile":w["profile"],"at":at,"evidence":id}),
        )?;
        Ok(action)
    })
}

impl product::Job for Run<'_> {
    fn ledger(&self) -> &Ledger {
        self.db
    }

    fn build(&mut self, job: &Value) -> Result<Value> {
        self.current(now()?)?;
        let reserve = crate::call(
            "workflow.reserve",
            &[
                job.clone(),
                json!({"budget":self.permit["budget"],
            "cap":self.permit["reserve"],"model":self.candidate["source"]}),
                json!([]),
                json!(false),
            ],
        )?;
        let job = self.save(job, reserve, "RESERVE")?;
        record_job(&job);
        watch::attempt(number(&job["attempt"]) as usize, Stage::Build);
        let (dir, base) = (self.dir, self.base);
        let file = string(&self.candidate["file"])?;
        let title = string(&self.candidate["title"])?;
        self.task.implement(dir, self.candidate, self.before)?;
        ensure!(
            git(dir, &["diff", "--name-only", base], None)? == format!("{file}\n"),
            "SCOPE"
        );
        git(dir, &["add", "--", file], None)?;
        ensure!(
            git(dir, &["diff", "--cached", "--name-status", base], None)? == format!("M\t{file}\n")
                && git(dir, &["diff", "--cached", "--summary", base], None)?.is_empty(),
            "SCOPE"
        );
        git(dir, &["commit", "-m", title], None)?;
        let head = revision(dir, "HEAD")?;
        let tree = revision(dir, "HEAD^{tree}")?;
        ensure!(
            git(dir, &["show", "-s", "--format=%P", &head], None)?.trim() == base,
            "PARENT"
        );

        let candidate = json!({"head":head,"tree":tree,"file":file,"title":title});
        record(self.log, "IMPLEMENTED", &candidate)?;
        self.save(
            &job,
            json!({"phase":"VERIFY","candidate":candidate}),
            "IMPLEMENTED",
        )
        .inspect(record_job)
    }

    fn verify(&mut self, job: &Value) -> Result<Value> {
        watch::stage(Stage::Verify);
        let dir = self.dir;
        let (measured, next) = self.task.verify(dir, self.candidate, self.before)?;
        ensure!(
            git(dir, &["status", "--porcelain"], None)?.is_empty(),
            "DIRTY_CANDIDATE"
        );

        ensure!(
            revision(dir, "HEAD")? == job["candidate"]["head"],
            "CANDIDATE_CHANGED"
        );
        record(self.log, "VERIFIED", &measured)?;
        let proof = json!({"orderDigest":job["orderDigest"],"selectionRef":job["selectionRef"],
            "head":job["candidate"]["head"],"tree":job["candidate"]["tree"],
            "baseline":digest(self.before),"measurement":digest(&measured)});
        let reference = digest(&proof);
        self.db
            .atomic(|| {
                self.db.put("proof", &reference, &proof)?;
                self.save(
                job,
                json!({"phase":"PUBLISHING","proofRef":reference,"measured":measured,"next":next}),
                "VERIFIED",
            )
            })
            .inspect(|verified| {
                record_job(verified);
                watch::mark(Mark::Verified, None);
            })
    }

    fn publish(&mut self, job: &Value) -> Result<Value> {
        let (dir, base, target, branch) = (self.dir, self.base, self.target, &self.branch);
        let head = oid(&job["candidate"]["head"])?;
        if job["pushed"] != true {
            watch::stage(Stage::Publish);
            let reference = format!("refs/heads/{branch}");
            github::preflight(target, base)?;
            record(self.log, "PUSH", &json!({"branch":branch,"head":head}))?;
            let issued = self.issue(job, "createRef", "PUSH")?;
            transfer(
                dir,
                &[
                    "push",
                    &format!("--force-with-lease={reference}:"),
                    &target.remote(),
                    &format!("{head}:{reference}"),
                ],
            )?;

            watch::mark(Mark::Sent, None);
            return Ok(issued);
        }
        if job["pr"].is_null() {
            watch::stage(Stage::Publish);
            let file = string(&job["candidate"]["file"])?;
            let title = string(&job["candidate"]["title"])?;
            let description =
                self.task
                    .description(self.candidate, self.before, &job["measured"])?;
            let body = format!(
                "{description}\n\n変更対象は `{file}` のみです。\n\n基点 `{base}`\n\n候補 `{head}`\n\nPR と push の CI に合格し、仮マージを照合した後にマージし、反映されたコミットを再計測します。"
            );

            record(self.log, "OPEN_PR", &json!({"branch":branch}))?;
            let issued = self.issue(job, "createPR", "OPEN_PR")?;
            let pr = github::open(target, branch, head, title, &body)?;
            watch::mark(Mark::Sent, None);
            return self.save(&issued, json!({"pr":pr}), "PR_RESPONSE");
        }
        let pr = job["pr"].as_u64().context("PR")?;
        if job["phase"] == "PUBLISHING" {
            let (preview, ci, check) = wait_for_ci(dir, target, pr, branch, base, head)?;
            record(
                self.log,
                "CI_PASSED",
                &json!({"pr":pr,"preview":preview,"head":head,"run":ci,"job":check}),
            )?;
            return self
                .save(
                    job,
                    json!({"phase":"PUBLISHED","preview":preview,"ci":ci,"check":check}),
                    "CI_PASSED",
                )
                .inspect(|published| {
                    record_job(published);
                    watch::mark(Mark::Ci, None);
                });
        }
        let preview = oid(&job["preview"])?;
        watch::stage(Stage::Merge);
        ensure!(
            job["phase"] == "PUBLISHED" && job["ci"].is_u64() && job["check"].is_u64(),
            "CI"
        );
        record(
            self.log,
            "MERGE",
            &json!({"pr":pr,"preview":preview,"head":head}),
        )?;
        let issued = self.issue(job, "merge", "MERGE")?;
        let merge = github::merge(target, pr, head)?;
        watch::mark(Mark::MergeReply, None);
        record(self.log, "MERGE_RESPONSE", &json!({"pr":pr,"merge":merge}))?;
        self.save(&issued, json!({"response":merge}), "MERGE_RESPONSE")
    }

    fn observe(&mut self, job: &Value) -> Result<Value> {
        watch::stage(Stage::Confirm);
        let (dir, base, target) = (self.dir, self.base, self.target);
        let head = oid(&job["candidate"]["head"])?;
        match job["pending"].as_str() {
            Some("createRef") => {
                transfer(
                    dir,
                    &[
                        "fetch",
                        "--no-tags",
                        &target.remote(),
                        &format!("refs/heads/{}", self.branch),
                    ],
                )?;
                ensure!(revision(dir, "FETCH_HEAD")? == head, "REF_CHANGED");
                return self
                    .save(job, json!({"pending":null,"pushed":true}), "PUSHED")
                    .inspect(|confirmed| {
                        record_job(confirmed);
                        watch::mark(Mark::Ref, None);
                    });
            }
            Some("createPR") => {
                let pr = job["pr"].as_u64().context("PR")?;
                github::confirm_open(target, pr, &self.branch, base, head)?;
                record(self.log, "PR_CREATED", &json!({"pr":pr,"head":head}))?;
                return self
                    .save(job, json!({"pending":null}), "PR_CREATED")
                    .inspect(|confirmed| {
                        record_job(confirmed);
                        watch::mark(Mark::Pr, Some(pr));
                    });
            }
            Some("merge") => (),
            _ => bail!("PENDING"),
        }
        let pr = job["pr"].as_u64().context("PR")?;
        let merge = oid(&job["response"])?;
        let sent = Instant::now();
        let timeout = Duration::from_secs(60);
        let delay = Duration::from_secs(3);
        while !github::confirmed(target, pr, base, head, merge)?
            || !verify_merge(
                dir,
                target,
                &format!("refs/heads/{}", target.branch),
                base,
                head,
                merge,
            )?
        {
            ensure!(sent.elapsed() < timeout, "MERGE_UNCONFIRMED");
            watch::wait(WaitFor::Confirm, Instant::now() + delay, sent + timeout);
            sleep(delay);
            watch::stage(Stage::Confirm);
        }

        let w = watch(job, merge, now()?)?;
        let merged = self.db.atomic(|| {
            self.db.append("watch", &scope(job)?, &w)?;
            self.save(
                job,
                json!({"phase":"MERGED","pending":null,"merge":merge}),
                "MERGED",
            )
        })?;
        record_job(&merged);
        watch::mark(Mark::Merged, None);
        record(self.log, "MERGED", &json!({"merge":merge,"tree":w["tree"]}))?;
        Ok(merged)
    }
}

#[test]
fn replay_must_match_the_confirmed_tree_the_candidate_and_the_observation_period() -> Result<()> {
    for (at, actual, expected) in [
        (99, 0, "UNVERIFIED"),
        (101, 0, "OBSERVED"),
        (101, 1, "REEVALUATE"),
        (3700, 0, "UNVERIFIED"),
    ] {
        let db = Ledger::open(Path::new(":memory:"))?;
        let key = "1/example";
        let sample = json!({"warnings":0});
        let mut job = Value::Null;
        for phase in [
            "ADMITTED",
            "BUILD",
            "VERIFY",
            "PUBLISHING",
            "PUBLISHED",
            "ISSUED",
            "MERGED",
        ] {
            job = db.atomic(|| {
                db.save(
                    &job,
                    json!({"phase":phase,"owner":1,"id":key,
                "order":{"repo":1,"target":"main","workId":"example","profile":"test"},
                "candidate":{"tree":"tree"},"merge":"commit","measured":sample}),
                    phase,
                    100,
                    Value::Null,
                )
            })?;
        }
        let w = watch(&job, "commit", 100)?;
        db.append("watch", &scope(&job)?, &w)?;
        assert!(ensure_observed(&db, "1/main", 101).is_err());
        for (field, bad) in [
            ("phase", "ISSUED"),
            ("pending", "merge"),
            ("merge", "other"),
            ("id", "2/example"),
        ] {
            let mut wrong = job.clone();
            wrong[field] = bad.into();
            assert!(product::check_merge(&w, &wrong).is_err());
        }
        let mut wrong = w.clone();
        wrong["tree"] = "other".into();
        assert!(follow(&db, &wrong, &job, &sample, 101).is_err());
        assert!(db.last("follow", key)?.is_null());
        let after = json!({"warnings":actual});
        assert_eq!(follow(&db, &w, &job, &after, at)?, expected);
        let event = db.last("follow", key)?;
        assert_eq!(event["action"], expected);
        ensure_observed(&db, "1/main", at)?;
        assert_eq!(
            db.get("outcome", string(&event["evidence"])?)?["after"],
            after
        );
    }
    Ok(())
}

#[test]
fn an_order_must_be_ready_before_admission_and_expiry_settles_only_once() -> Result<()> {
    let db = Ledger::open(Path::new(":memory:"))?;
    let scope = "1/main";
    let base = "a".repeat(40);
    let p = json!({"scope":scope,"maxOrders":1,"reserve":1,"budget":1,"causeLimit":1,
        "freshness":100,"expiresAt":200,"profiles":{"rust":{}}});
    let order = json!({"repo":1,"target":"main","workId":"example","base":base});
    let c = json!({"id":"finding","profile":"rust","order":order,"cause":"test",
        "priority":0,"impact":1,"firstSeen":0,"reason":"PROPOSE","version":1});
    let s = json!({"selected":c["id"],"candidates":[c],"base":base,
        "until":99,"delegation":digest(&p)});
    let claim = |at| delegation::claim(&db, &p, &s, &c, 200, || Ok(at), |_, _| Ok(()));
    assert!(claim(100).is_err());
    db.append("intake", scope, &s)?;
    assert!(claim(200).is_err());
    let key = claim(100)?.context("ADMISSION")?;
    assert!(claim(100).is_err());
    assert!(delegation::start(&db, &p, &key, |_| unreachable!(), |_| unreachable!()).is_err());
    db.put("ready", &key, &json!(digest(&s)))?;
    delegation::start(
        &db,
        &p,
        &key,
        |order| {
            let row = json!({"id":key,"order":order,"phase":"ADMITTED","owner":1});
            db.atomic(|| db.save(&Value::Null, row, "ADMIT", 100, Value::Null))
        },
        |job| {
            let mut state = job.clone();
            for phase in [
                "BUILD",
                "VERIFY",
                "PUBLISHING",
                "PUBLISHED",
                "ISSUED",
                "MERGED",
            ] {
                let row =
                    json!({"phase":phase,"cost":1,"merge":"commit","candidate":{"tree":"tree"}});
                state = db.atomic(|| db.save(&state, row, phase, 100, Value::Null))?;
            }
            db.append("watch", scope, &watch(&state, "commit", 100)?)
        },
    )?;
    assert!(db.atomic(|| ensure_observed(&db, scope, 3699)).is_err());
    assert_eq!(db.last("slot", scope)?["key"], key);
    for _ in 0..2 {
        db.atomic(|| ensure_observed(&db, scope, 3700))?;
    }
    assert_eq!(db.last("follow", &key)?["action"], "OVERDUE");
    assert_eq!(db.last("slot", scope)?["released"], key);
    assert_eq!(db.history("follow", &key)?.as_array().unwrap().len(), 1);
    assert_eq!(
        db.last("usage", &digest(&p))?,
        json!({"count":1,"spent":1,"reserved":0})
    );
    assert!(!delegation::available(&db, &p)?);
    Ok(())
}
