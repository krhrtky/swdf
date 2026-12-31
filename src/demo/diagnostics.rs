use super::*;
use crate::{
    candidate_git::{GIT_CALLS, git},
    github::Github,
};

fn diagnose(f: &Factory, order: &Value) -> Result<Value> {
    f.client().diagnose("demo", &order.to_string())
}

#[test]
fn a56_order_errors_and_each_mismatched_expression_have_distinct_advice() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.connect()?;
    f.refresh_target(&s.order)?;
    let raw = s.order.to_string().replacen('{', r#"{"repo":101,"#, 1);
    let invalid = f.client().diagnose("demo", &raw)?;
    assert_eq!(invalid["diagnostics"][0]["code"], "INVALID_ORDER");
    assert_eq!(invalid["nextAction"]["code"], "REVISE_ORDER");

    let mut conflicting = s.order.clone();
    conflicting["criteria"][1]["given"] = conflicting["criteria"][0]["given"].clone();
    let conflict = diagnose(&f, &conflicting)?;
    assert_eq!(conflict["diagnostics"][0]["code"], "CONTRADICTION");
    assert_eq!(conflict["diagnostics"][0]["subject"], "AC-2");
    assert_eq!(conflict["nextAction"]["code"], "REVISE_AC");

    let mut forbidden = s.order.clone();
    forbidden["files"] = json!(["src/search.ts"]);
    let before = GIT_CALLS.get();
    let rejected = diagnose(&f, &forbidden)?;
    assert_eq!(GIT_CALLS.get(), before);
    assert_eq!(rejected["diagnostics"][0]["code"], "FILE_NOT_ALLOWED");
    assert_eq!(rejected["diagnostics"][0]["subject"], "src/search.ts");
    assert_eq!(rejected["nextAction"]["code"], "REVISE_SCOPE");
    assert_eq!(
        rejected["unchecked"],
        json!(["BASE_EXPRESSION", "REPRODUCTION", "APPROVAL_PLAN"])
    );

    let mut s = Simulation::load(true)?;
    let repo = s.dir.path().join("repo");
    for (file, expression) in [("src/pager.ts", "1"), ("src/remaining.ts", "true")] {
        let m = &s.config["profile"]["modules"][file];
        let prefix = m["prefix"].as_str().unwrap();
        let suffix = m["suffix"].as_str().unwrap();
        std::fs::write(repo.join(file), format!("{prefix}{expression}{suffix}"))?;
    }
    git(
        &repo,
        &["commit", "-am", "Expose two incompatible expression types"],
        None,
    )?;
    s.order["base"] = git(&repo, &["rev-parse", "HEAD"], None)?.trim().into();
    let s = Rc::new(s);
    let f = s.connect()?;
    f.refresh_target(&s.order)?;
    let mismatch = diagnose(&f, &s.order)?;
    for (index, file) in ["src/pager.ts", "src/remaining.ts"].iter().enumerate() {
        assert_eq!(mismatch["diagnostics"][index]["code"], "PROFILE_MISMATCH");
        assert_eq!(mismatch["diagnostics"][index]["subject"], *file);
    }
    assert_eq!(mismatch["nextAction"]["code"], "REVIEW_PROFILE");
    assert_eq!(mismatch["nextAction"]["actor"], "maintainer");
    Ok(())
}

#[test]
fn a57_only_the_protected_repository_is_a_self_change() -> Result<()> {
    for (repo, action) in [(101, "MAINTENANCE_PR"), (202, "DECIDE")] {
        let mut s = Simulation::load(false)?;
        s.config["factoryRepo"] = json!(101);
        s.config["repo"] = json!(repo);
        s.order["repo"] = json!(repo);
        let s = Rc::new(s);
        let f = s.connect()?;
        if repo != 101 {
            f.refresh_target(&s.order)?;
        }
        let before = GIT_CALLS.get();
        let response = diagnose(&f, &s.order)?;
        assert_eq!(response["nextAction"]["code"], action);
        if repo == 101 {
            assert_eq!(GIT_CALLS.get(), before);
            assert_eq!(response["status"], "CLOSED");
            assert_eq!(response["diagnostics"][0]["code"], "SELF_MODIFICATION");
        }
        assert_eq!(response["canAdmit"], false);
        assert!(f.ledger.load(&key_of(&s.order))?.is_null());
    }
    Ok(())
}

struct NoExternalCalls(Rc<Simulation>);

impl Services for NoExternalCalls {
    fn now(&self) -> u64 {
        self.0.now()
    }
    fn authorize(&self, principal: &str, key: &str) -> Result<bool> {
        self.0.authorize(principal, key)
    }
    fn reserve(&self, _: &Value) -> Result<bool> {
        panic!("reserved while diagnosing")
    }
    fn continuity(&self, _: &str, _: &str) -> Result<bool> {
        panic!("consulted continuity")
    }
}

impl Github for NoExternalCalls {
    fn identifies(&self, _: &Value) -> bool {
        panic!("called GitHub")
    }
    fn target_head(&self, _: &Value) -> Result<String> {
        panic!("called GitHub")
    }
    fn admit(&self, _: &Value) -> Result<()> {
        panic!("called GitHub")
    }
    fn prepare(&self, _: &str, _: &Value) -> Result<Value> {
        panic!("called GitHub")
    }
    fn send(&self, _: &Value, _: &dyn Fn(u64) -> bool) -> Result<Value> {
        panic!("called GitHub")
    }
    fn observe(&self, _: &Value, _: &Value) -> Result<Value> {
        panic!("called GitHub")
    }
    fn closed(&self, _: &Value, _: u64) -> Result<bool> {
        panic!("called GitHub")
    }
}

fn snapshot(f: &Factory) -> Result<(u64, i64, String)> {
    let db = &f.ledger.db;
    Ok((
        db.total_changes(),
        db.query_row("PRAGMA data_version", [], |row| row.get(0))?,
        git(&f.candidate.repo, &["show-ref"], None)?,
    ))
}

#[test]
fn a58_read_only_before_and_after_real_adoption_and_approval() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let mut f = s.connect()?;
    let key = key_of(&s.order);
    f.refresh_target(&s.order)?;
    f.github = Box::new(NoExternalCalls(s.clone()));
    f.services = Rc::new(NoExternalCalls(s.clone()));
    let before = snapshot(&f)?;
    let first = diagnose(&f, &s.order)?;
    assert_eq!(first["stage"], "ADOPTION");
    assert_eq!(first["status"], "READY");
    assert_eq!(first["canRequestApproval"], false);
    assert_eq!(first["canAdmit"], false);
    assert_eq!(diagnose(&f, &s.order)?, first);
    assert_eq!(snapshot(&f)?, before);
    assert!(f.ledger.load(&key)?.is_null());
    assert!(f.ledger.last("individualRequest", &key)?.is_null());
    s.qualify(&f)?;
    let auth = f.auth();
    seed_proposal(&auth.gov(), &s.order, s.now())?;
    let before = snapshot(&f)?;
    let pending = f.client().readiness("demo", &key)?;
    assert_eq!(pending["stage"], "APPROVAL");
    assert_eq!(pending["status"], "UNKNOWN");
    assert_eq!(pending["canRequestApproval"], false);
    assert_eq!(snapshot(&f)?, before);
    let data = auth.draft(&s.order, s.now() + 600, &Value::Null)?;
    auth.approve(&seal(&s.maintainer, &data))?;
    s.now.set(s.now() + 1);
    let before = snapshot(&f)?;
    let approved = f.client().readiness("demo", &key)?;
    assert_eq!(approved["stage"], "ADMISSION");
    assert_eq!(approved["canAdmit"], true);
    assert_eq!(approved["nextAction"]["code"], "SUBMIT");
    assert_eq!(diagnose(&f, &s.order)?, approved);
    let mut altered = s.order.clone();
    altered["goal"] = "別の目的".into();
    assert_eq!(
        diagnose(&f, &altered)?["diagnostics"][0]["code"],
        "KEY_CONFLICT"
    );
    assert_eq!(snapshot(&f)?, before);
    assert!(f.ledger.get("individualReady", &key)?.is_null());
    Ok(())
}

#[test]
fn a64_no_inspection_without_access_current_evidence_and_matching_target() -> Result<()> {
    let s = Rc::new(Simulation::load(false)?);
    let f = s.connect()?;
    let key = key_of(&s.order);
    let before = GIT_CALLS.get();
    let absent = f
        .client()
        .readiness("outsider", &key)
        .unwrap_err()
        .to_string();
    let unavailable = diagnose(&f, &s.order)?;
    assert_eq!(unavailable["status"], "UNKNOWN");
    assert_eq!(
        unavailable["diagnostics"][0]["code"],
        "EVIDENCE_UNAVAILABLE"
    );
    assert_eq!(GIT_CALLS.get(), before);
    f.refresh_target(&s.order)?;
    let before = GIT_CALLS.get();
    let mut wrong_branch = s.order.clone();
    wrong_branch["target"] = "other".into();
    assert_eq!(diagnose(&f, &wrong_branch)?["status"], "UNKNOWN");
    let mut wrong_base = s.order.clone();
    wrong_base["base"] = "a".repeat(40).into();
    assert_eq!(
        diagnose(&f, &wrong_base)?["diagnostics"][0]["code"],
        "BASE_MISMATCH"
    );
    s.now.set(s.now() + 60);
    assert_eq!(diagnose(&f, &s.order)?["status"], "UNKNOWN");
    assert_eq!(GIT_CALLS.get(), before);

    f.refresh_target(&s.order)?;
    s.approve(&f)?;
    let before = GIT_CALLS.get();
    let denied = f
        .client()
        .readiness("outsider", &key)
        .unwrap_err()
        .to_string();
    assert_eq!(denied, absent);
    assert_eq!(denied, "ACCESS");
    assert!(
        f.client()
            .diagnose("outsider", &s.order.to_string())
            .is_err()
    );
    assert_eq!(GIT_CALLS.get(), before);
    let visible = diagnose(&f, &s.order)?;
    assert_eq!(visible["status"], "READY");
    assert!(GIT_CALLS.get() > before);
    let text = visible.to_string();
    let approval = f.ledger.get("approval", &key)?;
    for secret in [
        "private-AC-1",
        "last-twenty",
        s.vault().to_str().unwrap(),
        approval["signature"].as_str().unwrap(),
        s.order["problem"].as_str().unwrap(),
    ] {
        assert!(!text.contains(secret));
    }
    Ok(())
}
