use super::*;
use crate::{autonomy::string, digest, ledger::Ledger};
use anyhow::bail;

pub(super) struct Run<'a> {
    pub dir: &'a Path,
    pub base: &'a str,
    pub branch: String,
    pub config: &'a RustProfile,
    pub work: &'a Work,
    pub before: &'a Value,
    pub log: &'a mut File,
    pub db: &'a Ledger,
}

impl Run<'_> {
    fn save(&self, job: &Value, patch: Value, event: &str) -> Result<Value> {
        self.db
            .atomic(|| self.db.save(job, patch, event, now()?, Value::Null))
    }

    pub fn execute(mut self, selection: &Value, mut report: Value) -> Result<Value> {
        let target = &self.config.github;
        let scope = format!("{}/{}", target.id, target.branch);
        let work_id = digest(selection);
        ensure!(
            report["selectionRef"] == work_id && selection["base"] == self.base,
            "SELECTION"
        );
        let key = format!("{}/{work_id}", target.id);
        let order = json!({"repo":target.id,"target":target.branch,"base":self.base,
            "workId":work_id,"selected":selection["selected"],"profile":selection["profile"]});
        let admitted = self.db.atomic(|| {
            ensure!(
                self.db.last("intake", &scope)? == *selection,
                "STALE_SELECTION"
            );
            ensure_observed(self.db, &scope, now()?)?;
            self.db.put(
                "assignment",
                &key,
                &json!({"selection":selection,"selectionRef":work_id,"order":order}),
            )?;
            self.save(
                &Value::Null,
                json!({"id":key,"phase":"ADMITTED","order":order,"owner":1,
                "selectionRef":work_id,"branch":self.branch}),
                "ADMITTED",
            )
        })?;
        let job = match product::drive(&mut self, &admitted) {
            Ok(job) => job,
            Err(error) => {
                let current = self.db.load(&key)?;
                if current["pending"].is_null() && current["phase"] != "MERGED" {
                    self.save(
                        &current,
                        json!({"phase":"HELD","reason":error.to_string()}),
                        "HELD",
                    )?;
                }
                return Err(error);
            }
        };
        let watch = self.db.last("watch", &scope)?;
        product::check_merge(&watch, &job)?;
        let after = match self.replay(&job) {
            Ok(value) => value,
            Err(error) => {
                self.db.append(
                    "follow",
                    &key,
                    &json!({"key":key,"action":"UNVERIFIED","merge":job["merge"],
                    "at":now()?,"reason":error.to_string()}),
                )?;
                return Err(error);
            }
        };
        record(self.log, "MEASURED", &after)?;
        let result = follow(self.db, &watch, &job, &after, now()?)?;
        ensure!(result == "OBSERVED", "POST_MERGE_REGRESSION {result}");
        report["key"] = key.into();
        report["result"] = result.into();
        report["after"] = after;
        report["next"] = job["next"].clone();
        for field in ["head", "tree"] {
            report[field] = job["candidate"][field].clone();
        }
        for field in ["pr", "ci", "merge", "auditRef"] {
            report[field] = job[field].clone();
        }
        Ok(report)
    }

    fn replay(&self, job: &Value) -> Result<Value> {
        checkout(self.dir, oid(&job["merge"])?)?;
        cargo(self.dir, &["clean", "-p", &self.config.package])?;
        self.work.replay(self.dir, self.config, self.before)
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
        }
    }
    Ok(())
}

fn watch(job: &Value, merge: &str, at: u64) -> Result<Value> {
    let deadline = at.checked_add(3600).context("DEADLINE")?;
    Ok(
        json!({"key":job["id"],"profile":job["order"]["profile"],"tree":job["candidate"]["tree"],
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
        let job = self.save(job, json!({"phase":"BUILD"}), "BUILD")?;
        let (dir, base, config, work) = (self.dir, self.base, self.config, self.work);
        let (file, title) = match work {
            Work::Cli(issue) => (SOURCE, issue.title().to_owned()),
            Work::Repository(survey) => (survey.file(), survey.title()),
        };
        cargo(dir, &["fmt", "--package", &config.package, "--", "--check"])?;
        let source = dir.join(file);
        let original = fs::read_to_string(&source)?;
        let candidate = match work {
            Work::Cli(issue) => repair::implement(&original, *issue)?,
            Work::Repository(survey) => survey.implement(&original)?,
        };
        fs::write(&source, candidate)?;
        cargo(dir, &["fmt", "--package", &config.package])?;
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
        git(dir, &["commit", "-m", &title], None)?;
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
    }

    fn verify(&mut self, job: &Value) -> Result<Value> {
        let (dir, config, work, before) = (self.dir, self.config, self.work, self.before);
        let (measured, next) = work.measure(dir, config, before)?;
        cargo(
            dir,
            &[
                "clippy",
                "--locked",
                "-p",
                &config.package,
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ],
        )?;
        cargo(
            dir,
            &[
                "test",
                "--locked",
                "-p",
                &config.package,
                "--",
                "--test-threads=4",
            ],
        )?;
        ensure!(
            git(dir, &["status", "--porcelain"], None)?.is_empty(),
            "DIRTY_CANDIDATE"
        );

        ensure!(
            revision(dir, "HEAD")? == job["candidate"]["head"],
            "CANDIDATE_CHANGED"
        );
        record(self.log, "VERIFIED", &measured)?;
        self.save(
            job,
            json!({"phase":"PUBLISHING","measured":measured,"next":next}),
            "VERIFIED",
        )
    }

    fn publish(&mut self, job: &Value) -> Result<Value> {
        let (dir, base, target, branch) = (self.dir, self.base, &self.config.github, &self.branch);
        let head = oid(&job["candidate"]["head"])?;
        if job["pushed"] != true {
            let reference = format!("refs/heads/{branch}");
            github::preflight(target, base)?;
            record(self.log, "PUSH", &json!({"branch":branch,"head":head}))?;
            let issued = self.save(job, json!({"pending":"createRef"}), "PUSH")?;
            transfer(
                dir,
                &[
                    "push",
                    &format!("--force-with-lease={reference}:"),
                    &target.remote(),
                    &format!("{head}:{reference}"),
                ],
            )?;

            return Ok(issued);
        }
        if job["pr"].is_null() {
            let (work, before, measured) = (self.work, self.before, &job["measured"]);
            let file = string(&job["candidate"]["file"])?;
            let title = string(&job["candidate"]["title"])?;
            let description = match work {
                Work::Cli(issue) => format!(
                    "SWDF の自己保守ワーカーが CLI の不正な UTF-8 入力を計測し、失敗件数が最も多い `{}` を選定しました。\n\n| 条件 | 修正前の失敗 | 候補の失敗 |\n|---|---:|---:|\n| 引数（9例） | {} | {} |\n| 標準入力（6例） | {} | {} |",
                    issue.key(),
                    before["arguments"],
                    measured["arguments"],
                    before["input"],
                    measured["input"]
                ),
                Work::Repository(survey) => survey.description(before, measured),
            };
            let body = format!(
                "{description}\n\n変更対象は `{file}` のみです。\n\n基点 `{base}`\n\n候補 `{head}`\n\nPR と push の CI に合格し、仮マージを照合した後にマージし、反映されたコミットを再計測します。"
            );

            record(self.log, "OPEN_PR", &json!({"branch":branch}))?;
            let issued = self.save(job, json!({"pending":"createPR"}), "OPEN_PR")?;
            let pr = github::open(target, branch, head, title, &body)?;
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
            return self.save(
                job,
                json!({"phase":"PUBLISHED","preview":preview,"ci":ci,"check":check}),
                "CI_PASSED",
            );
        }
        let preview = oid(&job["preview"])?;
        ensure!(
            job["phase"] == "PUBLISHED" && job["ci"].is_u64() && job["check"].is_u64(),
            "CI"
        );
        record(
            self.log,
            "MERGE",
            &json!({"pr":pr,"preview":preview,"head":head}),
        )?;
        let issued = self.save(job, json!({"phase":"ISSUED","pending":"merge"}), "MERGE")?;
        let merge = github::merge(target, pr, head)?;
        record(self.log, "MERGE_RESPONSE", &json!({"pr":pr,"merge":merge}))?;
        self.save(&issued, json!({"response":merge}), "MERGE_RESPONSE")
    }

    fn observe(&mut self, job: &Value) -> Result<Value> {
        let (dir, base, target) = (self.dir, self.base, &self.config.github);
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
                return self.save(job, json!({"pending":null,"pushed":true}), "PUSHED");
            }
            Some("createPR") => {
                let pr = job["pr"].as_u64().context("PR")?;
                github::confirm_open(target, pr, &self.branch, base, head)?;
                record(self.log, "PR_CREATED", &json!({"pr":pr,"head":head}))?;
                return self.save(job, json!({"pending":null}), "PR_CREATED");
            }
            Some("merge") => (),
            _ => bail!("PENDING"),
        }
        let pr = job["pr"].as_u64().context("PR")?;
        let merge = oid(&job["response"])?;
        let sent = Instant::now();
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
            ensure!(
                sent.elapsed() < Duration::from_secs(60),
                "MERGE_UNCONFIRMED"
            );
            sleep(Duration::from_secs(3));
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
