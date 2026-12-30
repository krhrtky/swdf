use super::*;
use crate::{
    authority::Authority,
    candidate::Candidate,
    demo::{LocalReview, Simulation},
    factory::{Factory, Services},
    key_of,
    ledger::Ledger,
    verifier::Verifier,
};

struct Trial {
    sim: Rc<Simulation>,
    http: Rc<Model>,
    operations: RefCell<Vec<String>>,
    cancel_on: Option<&'static str>,
    policy_until: u64,
}

impl Services for Trial {
    fn now(&self) -> u64 {
        self.sim.now()
    }
    fn authorize(&self, principal: &str, id: &str) -> Result<bool> {
        self.sim.authorize(principal, id)
    }
    fn reserve(&self, payment: &Value) -> Result<bool> {
        self.sim.reserve(payment)
    }
    fn continuity(&self, audit_ref: &str, operation: &str) -> Result<bool> {
        let row = Ledger::read_only(self.sim.vault())?.audit(audit_ref)?;
        assert_eq!(row["id"], key_of(&self.sim.order));
        let mut operations = self.operations.borrow_mut();
        if operations.is_empty() {
            self.http
                .freeze(&self.sim.dir.path().join("repo"), &row["candidate"])?;
        }
        let unique = !operations.iter().any(|previous| previous == operation);
        operations.push(operation.to_owned());
        Ok(unique)
    }
}

impl Broker for Rc<Trial> {
    fn authorize(&self, scope: &Value) -> Result<Value> {
        let token = self.http.authorize(scope)?;
        let path = text(&scope["path"])?;
        if scope["role"] != "reader" && self.cancel_on.is_some_and(|route| path.ends_with(route)) {
            let sim = &self.sim;
            Authority {
                ledger: &Ledger::open(sim.vault())?,
                config: &sim.config,
                keys: &sim.keys,
                clock: &|| sim.now(),
            }
            .revoke(&sim.order, "CANCELLED")?;
        }
        Ok(token)
    }
    fn attest(&self, facts: &Value) -> Result<Value> {
        let mut policy = self.http.attest(facts)?;
        policy["expiresAt"] = json!(self.policy_until);
        Ok(policy)
    }
    fn verify_run(&self, repo: u64, sha: &str, run: &Value) -> Result<bool> {
        self.http.verify_run(repo, sha, run)
    }
}

fn qualify(cancel_on: Option<&'static str>) -> Result<(Factory, Rc<Trial>)> {
    let mut sim = Simulation::load(false)?;
    let dir = sim.dir.path().join("repo");
    let answer = sim.answers.pop().context("FIXTURE")?;
    let candidate = Candidate::fixture(&dir, &sim.config, vec![answer])?;
    sim.config["mode"] = json!("qualification");
    sim.config["testRepository"] = json!(true);
    sim.config["github"] = json!({"name":"test/swdf","publisher":18,"merger":19,"statusActor":20});
    let sim = Rc::new(sim);
    let trial = Rc::new(Trial {
        sim: sim.clone(),
        http: Model::new(&sim.order, &sim.config),
        operations: RefCell::default(),
        cancel_on,
        policy_until: sim.now() + 60,
    });
    let mut rest = Rest::new(&dir, &sim.config, Box::new(trial.clone()))?;
    let http = trial.http.clone();
    rest.transport = Some(Box::new(move |r| http.respond(r)));
    let mut verifier = Verifier::new(
        &dir,
        &sim.dir.path().join("review.sqlite"),
        &sim.config,
        &sim.keys,
        Box::new(LocalReview(sim.clone())),
    )?;
    verifier.use_fixture();
    let factory = Factory::connect(
        sim.config.clone(),
        sim.keys.clone(),
        candidate,
        Box::new(rest),
        Box::new(verifier),
        trial.clone(),
    )?;
    sim.approve(&factory)?;
    Ok((factory, trial))
}

fn delegated_pr(factory: &Factory, trial: &Trial) -> Result<Value> {
    let sim = &trial.sim;
    let admitted = factory.admit(&sim.order.to_string())?;
    let built = factory.build(&admitted["job"], &json!([]), &json!({}))?;
    let mut job = factory.verify(&built)?;
    assert_eq!(job["phase"], "PUBLISHING", "{}", job["reason"]);
    for kind in ["createRef", "createPR"] {
        let issued = factory.publish(&job)?;
        assert_eq!(issued["pending"], kind);
        job = factory.observe(&issued, false)?;
    }
    factory.ledger.atomic(|| {
        factory.ledger.save(
            &job,
            json!({"approvalSource":"delegation","deadline":sim.now()+30}),
            "TEST_DELEGATED_CI",
            sim.now(),
            json!({}),
        )
    })
}

#[test]
fn a49_computing_and_running_checks_resume_only_when_due_and_issue_once() -> Result<()> {
    let (factory, trial) = qualify(None)?;
    let sim = &trial.sim;
    let key = key_of(&sim.order);
    let pr = delegated_pr(&factory, &trial)?;
    let http = &trial.http;
    http.ci("preview", "in_progress", None);
    let pull = http.state.borrow()["pulls"][0].clone();
    let mut computing = pull.clone();
    computing["mergeable"] = Value::Null;
    computing["mergeable_state"] = json!("unknown");
    computing["merge_commit_sha"] = Value::Null;
    http.state.borrow_mut()["pulls"][0] = computing.clone();
    factory.drive(&pr)?;
    let wait = factory.ledger.load(&key)?;
    assert_eq!(wait["ciWait"]["reason"], "TEST_MERGE");
    assert_eq!(wait["ciWait"]["deadline"], pr["deadline"]);
    assert_eq!(wait["ciWait"]["nextPoll"], sim.now() + 5);
    assert!(wait["ciWait"]["sha"].is_null());
    assert!(wait["pending"].is_null());
    assert_eq!(trial.operations.borrow().len(), 2);
    let grants = http.grants.borrow().len();
    sim.now.set(sim.now() + 4);
    factory.drive(&wait)?;
    factory.resume(&key, id(&wait["version"])?, id(&wait["owner"])?, |_| true)?;
    assert_eq!(http.grants.borrow().len(), grants);
    let acquired = factory.ledger.load(&key)?;
    assert_eq!(acquired["ciWait"], wait["ciWait"]);
    sim.now.set(sim.now() + 1);
    http.state.borrow_mut()["pulls"][0] = pull.clone();
    factory.drive(&acquired)?;
    let checks = factory.ledger.load(&key)?;
    assert_eq!(checks["ciWait"]["reason"], "CHECKS");
    assert_eq!(checks["ciWait"]["sha"], http.state.borrow()["preview"]);
    assert_eq!(checks["ciWait"]["deadline"], pr["deadline"]);
    assert_eq!(trial.operations.borrow().len(), 2);
    assert_eq!(http.calls.borrow().len(), 5);
    http.ci("preview", "completed", Some("success"));
    sim.now.set(id(&checks["ciWait"]["nextPoll"])?);
    let issued = factory.publish(&checks)?;
    let published = factory.observe(&issued, false)?;
    assert_eq!(published["statusSha"], checks["ciWait"]["sha"]);
    assert!(published["ciWait"].is_null());
    http.state.borrow_mut()["pulls"][0] = computing;
    factory.drive(&published)?;
    let ready = factory.ledger.load(&key)?;
    assert_eq!(ready["phase"], "PUBLISHED");
    assert_eq!(ready["ciWait"]["sha"], published["statusSha"]);
    assert_eq!(http.calls.borrow().len(), 6);
    sim.now.set(id(&ready["ciWait"]["nextPoll"])?);
    http.state.borrow_mut()["pulls"][0] = pull;
    factory.drive(&ready)?;
    let merged = factory.ledger.load(&key)?;
    assert_eq!(merged["phase"], "MERGED", "{}", merged["reason"]);
    assert_eq!(merged["attempt"], pr["attempt"]);
    assert_eq!(merged["deadline"], pr["deadline"]);
    assert_eq!(
        merged["done"],
        json!(["createRef", "createPR", "publishStatus", "merge"])
    );
    assert_eq!(trial.operations.borrow().len(), 4);
    assert_eq!(http.calls.borrow().len(), 7);
    Ok(())
}

#[test]
fn a49_deadline_target_switch_failure_and_revocation_stop_without_writing() -> Result<()> {
    for why in ["DEADLINE", "STATUS_TARGET", "CHECKS", "REVOKED"] {
        let (factory, trial) = qualify(None)?;
        let sim = &trial.sim;
        let key = key_of(&sim.order);
        let pr = delegated_pr(&factory, &trial)?;
        let http = &trial.http;
        http.ci("head", "queued", None);
        factory.drive(&pr)?;
        let waiting = factory.ledger.load(&key)?;
        assert_eq!(waiting["ciWait"]["sha"], pr["candidate"]["head"]);
        let grants = http.grants.borrow().len();
        if why == "REVOKED" {
            factory.auth().revoke(&sim.order, "CANCELLED")?;
        } else {
            let when = if why == "DEADLINE" {
                "deadline"
            } else {
                "nextPoll"
            };
            sim.now.set(id(&waiting["ciWait"][when])?);
        }
        let target = if why == "STATUS_TARGET" {
            "preview"
        } else {
            "head"
        };
        http.ci(
            target,
            "completed",
            Some(if why == "CHECKS" {
                "failure"
            } else {
                "success"
            }),
        );
        factory.drive(&waiting)?;
        let held = factory.ledger.load(&key)?;
        assert_eq!(held["phase"], "HELD", "{why}");
        assert_eq!(held["reason"], why);
        assert!(held["ciWait"].is_null());
        if matches!(why, "REVOKED" | "DEADLINE") {
            assert_eq!(http.grants.borrow().len(), grants);
        }
        assert_eq!(trial.operations.borrow().len(), 2);
        assert_eq!(http.calls.borrow().len(), 5);
    }
    Ok(())
}

#[test]
fn a12_factory_merges_the_separately_verified_tree_once() -> Result<()> {
    let (factory, trial) = qualify(None)?;
    let sim = &trial.sim;
    let key = key_of(&sim.order);
    let client = factory.client();
    let reply = client.submit("demo", &sim.order.to_string())?;
    let row = client.audit("demo", &key, text(&reply["auditRef"])?)?;
    assert_eq!(row["phase"], "MERGED", "{}", row["reason"]);
    let kinds = ["createRef", "createPR", "publishStatus", "merge"];
    assert_eq!(row["done"], json!(kinds));
    assert_eq!(
        *trial.operations.borrow(),
        kinds.map(|kind| format!("{key}/{kind}"))
    );
    let review = Ledger::read_only(&sim.dir.path().join("review.sqlite"))?;
    let reference = text(&row["proofRef"])?;
    let saved = review.get("proof", reference)?;
    assert_eq!(digest(&saved), reference);
    assert_eq!(saved, factory.ledger.get("proof", reference)?);
    assert_eq!(
        trial
            .http
            .calls
            .borrow()
            .iter()
            .filter(|call| call["method"] == "PUT")
            .count(),
        1
    );
    assert_eq!(row["merge"], trial.http.state.borrow()["refs"]["main"]);
    let commit = git(
        &sim.dir.path().join("repo"),
        &["show", "--no-patch", "--format=%P %T", oid(&row["merge"])?],
        None,
    )?;
    assert_eq!(
        commit.trim(),
        [
            oid(&sim.order["base"])?,
            oid(&row["candidate"]["head"])?,
            oid(&row["candidate"]["tree"])?
        ]
        .join(" ")
    );
    Ok(())
}

#[test]
fn a14_policy_expires_after_prepare_before_any_operation_is_issued() -> Result<()> {
    let (factory, trial) = qualify(None)?;
    let sim = &trial.sim;
    let admitted = factory.admit(&sim.order.to_string())?;
    let built = factory.build(&admitted["job"], &json!([]), &json!({}))?;
    let verified = factory.verify(&built)?;
    assert_eq!(verified["phase"], "PUBLISHING", "{}", verified["reason"]);
    let handle = factory.prepare(&verified)?.context("PREPARE")?;
    sim.now.set(trial.policy_until);
    let held = factory.consume(handle)?;
    assert_eq!(held["phase"], "HELD");
    assert_eq!(held["reason"], "PROTECTION");
    let operation = format!("{}/createRef", key_of(&sim.order));
    assert!(factory.ledger.get("operation", &operation)?.is_null());
    assert!(trial.operations.borrow().is_empty());
    assert!(trial.http.calls.borrow().is_empty());
    assert_eq!(trial.http.state.borrow()["refs"]["main"], sim.order["base"]);
    Ok(())
}

#[test]
fn a14_a21_revocation_during_authorization_blocks_dispatch_and_resend() -> Result<()> {
    for (path, pending, sent) in [
        ("/git/refs", "createRef", 3),
        ("/pulls/8/merge", "merge", 6),
    ] {
        let (factory, trial) = qualify(Some(path))?;
        let sim = &trial.sim;
        let key = key_of(&sim.order);
        let raw = sim.order.to_string();
        let result = factory.submit(&raw)?;
        let job = factory.ledger.audit(text(&result["auditRef"])?)?;
        assert_eq!(job["phase"], "UNKNOWN", "{}", job["reason"]);
        assert_eq!(job["pending"], pending);
        assert_eq!(factory.ledger.get("revoked", &key)?["reason"], "CANCELLED");
        let observed = factory.reconcile(&key, |seconds| sim.now.set(sim.now() + seconds))?;
        assert_eq!(observed["phase"], "UNKNOWN");
        assert_eq!(factory.client().submit("demo", &raw)?, observed);
        let trace = factory.ledger.trace(&key)?;
        let issues = trace
            .as_array()
            .context("TRACE")?
            .iter()
            .filter(|r| r["event"] == "ISSUE" && r["pending"] == pending);
        assert_eq!(issues.count(), 1);
        let calls = trial.http.calls.borrow();
        assert_eq!(calls.len(), sent);
        assert!(calls.iter().all(|r| r["path"] != path));
        assert_eq!(trial.http.state.borrow()["refs"]["main"], sim.order["base"]);
    }
    Ok(())
}
