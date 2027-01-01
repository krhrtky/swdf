use super::*;
use crate::{
    quint::{
        Machine, V, admission::State as Admission, autonomy::State as Autonomy,
        readiness::State as Readiness,
    },
    readiness::{Facts, Head, Stage, diagnose},
};
use rusqlite::{Connection, OpenFlags};

fn step<S: Machine>(from: &S, label: &'static str, matches: impl Fn(&S) -> bool) -> Result<S> {
    from.transitions()
        .into_iter()
        .find(|t| t.actions.iter().any(|(name, _)| *name == label) && matches(&t.state))
        .map(|t| t.state)
        .context(label)
}

fn inspect(model: &Readiness, facts: &Facts<'_>) -> Result<Readiness> {
    let seen = diagnose(facts);
    let next = &seen["nextAction"];
    let model = step(model, "Inspect", |_| true)?;
    assert_eq!(seen["proposal"]["id"], facts.proposal);
    assert_eq!(seen["proposal"]["version"], model.revision.json());
    assert_eq!(seen["orderDigest"], hash(facts.order.unwrap()));
    assert_eq!(seen["source"], model.route.json());
    assert_eq!(seen["stage"], model.display_stage().json());
    assert_eq!(seen["status"], model.status().json());
    assert_eq!(
        seen["canRequestApproval"],
        model.can_request_approval().json()
    );
    assert_eq!(seen["canAdmit"], model.can_admit().json());
    assert_eq!(
        json!([next["code"], next["actor"], next["trigger"]]),
        model.next_action().json()
    );
    assert_eq!(readiness::may_inspect(facts), model.git_read.truth());
    Ok(model)
}

fn approve(dir: &Path) -> Result<(Admission, Value)> {
    let (mut ledger, init) = Ledger::open(dir)?;
    let product = Repository::open(dir, init)?;
    let base = product
        .freeze(
            &checks::source(checks::ORIGINAL),
            None,
            "refs/heads/main",
            "PAGER-17 reproduction\n",
        )?
        .head;
    let profile = Profile::new(&base)?;
    let request = &profile.request;
    let order = &request["order"];
    let mut facts = Facts {
        proposal: "PAGER-17",
        version: 1,
        visible: true,
        stage: Stage::Proposed,
        order: Some(order),
        repo: 101,
        target: "main",
        factory_repo: 999,
        allowed_files: &["src/pager.ts"],
        head: None,
        now: START,
        next_at: None,
        findings: &[],
        profile_checked: false,
        reproduction_checked: false,
        plan_checked: false,
    };
    let draft = Readiness::initial()
        .into_iter()
        .find(|s| s.route == "individual".into() && s.facts == V::op("Set", vec!["base".into()]))
        .context("Readiness.init")?;
    let draft = inspect(&draft, &facts)?;
    facts.version = 2;
    facts.head = Some(Head {
        base: &base,
        observed_at: START,
        config_matches: true,
    });
    assert!(readiness::may_inspect(&facts));
    profile.preflight(&product.source(&base)?)?;
    facts.profile_checked = true;
    facts.reproduction_checked = true;
    facts.plan_checked = true;
    let revised = inspect(&step(&draft, "Revise", |_| true)?, &facts)?;
    let proposal = Admission::initial().pop().context("Admission.init")?;
    let adopted = step(&proposal, "Adopt", |_| true)?;
    facts.stage = Stage::Adopted;
    let ready = inspect(&step(&revised, "Adopt", |_| true)?, &facts)?;
    assert_eq!(request["ticket"], facts.proposal);
    assert_eq!(
        order["workId"],
        format!("{}-R{}", facts.proposal, facts.version)
    );
    assert_eq!(request["plan"]["orderDigest"], hash(order));
    assert_eq!(request["start"], "onApproval");
    let requested = step(&adopted, "Request", |_| true)?;
    facts.stage = Stage::SignatureRequested;
    let waiting = inspect(&step(&ready, "Request", |_| true)?, &facts)?;
    let approval = profile::sign(request, "maintainer");
    let registration = readiness::register(
        &approval,
        profile::mock_key("maintainer").public_key().as_ref(),
        request,
        &current(&profile, START, &profile.health(START)),
        None,
    )?;
    assert_eq!(registration, readiness::Registration::Queue);
    ledger.register(&approval, START)?;
    facts.stage = Stage::Approved;
    inspect(&step(&waiting, "Approve", |_| true)?, &facts)?;
    Ok((requested, approval))
}

fn replay<'a>(
    mut admission: Admission,
    history: impl Iterator<Item = &'a (String, Job)>,
    factory: &Factory,
    summary: &Value,
) -> Result<()> {
    let mut model = Autonomy::initial()
        .into_iter()
        .find(|s| s.route == "individual".into())
        .context("Autonomy.init")?;
    for (event, job) in history {
        let merge = job.operations.last().filter(|op| op.kind == "merge");
        match (event.as_str(), merge) {
            ("QUEUE", _) => {
                assert_eq!(job.phase, Phase::Queued);
                admission = step(&admission, "Register", |s| s.ticket.field("queued").truth())?;
            }
            ("ADMIT", _) => {
                admission = step(&admission, "Tick", |_| true)?;
                admission = step(&admission, "Read", |_| true)?;
                admission = step(&admission, "Admit", |_| true)?;
                assert_eq!(admission.admitted, 1.into());
                assert_eq!(json!(job.phase), model.phase.json());
                assert!(job.accepted_at.is_some() && job.trials.is_empty());
                let src = factory.product.source(&factory.profile.base)?;
                factory.profile.preflight(&src)?;
                model = step(&model, "Preflight", |s| s.checked.truth())?;
            }
            ("RESERVE", _) => {
                let n = job.trials.len();
                if n > 1 {
                    let failed = &job.trials[n - 2];
                    assert!(failed.evidence.is_some() && !failed.failures.is_empty());
                    model = step(&model, "Verify", |s| s.verdict == "REPAIRABLE".into())?;
                }
                model = step(&model, "Reserve", |_| true)?;
                assert_eq!(model.cost.json(), job.cost() / CAP);
                assert_eq!(
                    job.trials[n - 1].input,
                    profile::digest(&factory.input(job, n)?)
                );
            }
            ("HANDOFF", _) => {
                assert!(job.trials.last().unwrap().failures.is_empty());
                factory.proof(job)?;
                model = step(&model, "Verify", |s| s.verdict == "PASS".into())?;
            }
            ("SENT", Some(op)) => {
                assert!(!op.confirmed && job.merge.is_none());
                model = step(&model, "SubmitMerge", |_| true)?;
                assert_eq!(model.phase, "UNKNOWN".into());
            }
            ("CONFIRM", Some(op)) => {
                assert!(op.confirmed);
                model = step(&model, "Query", |s| s.phase.json() == json!(job.phase))?;
                assert_eq!(model.polls.json(), op.polls.len());
                assert_eq!(model.outcome, "WAIT".into());
            }
            ("OBSERVE", _) => {
                let report = &job.reports[0];
                assert_eq!(report.key, factory.profile.key());
                assert_eq!(report.merge, job.merge.as_ref().unwrap().head);
                assert_eq!(
                    report.revision,
                    hash(&factory.profile.revision["plan"]["observation"])
                );
                assert_eq!(report.result, observation::Finding::Met);
                model = step(&model, "Report", |s| {
                    s.reports == V::op("Set", vec!["MET".into()])
                })?;
                assert_eq!(summary["auditRef"], job.version);
                assert_eq!(summary["merge"]["head"], report.merge);
            }
            _ => {}
        }
    }
    assert_eq!(model.cost, 2.into());
    assert_eq!(model.writes, 1.into());
    assert_eq!(model.outcome, "OBSERVED".into());
    assert_eq!(model.outcome.json(), summary["outcome"]);
    Ok(())
}

#[test]
fn a59_diagnosis_to_observation_requires_registration_before_read() -> Result<()> {
    let dir = tempdir()?;
    let (requested, approval) = approve(dir.path())?;
    run(dir.path(), &demo_answers())?;
    let summary = follow_up(dir.path(), 100, 0, true)?;
    let factory = Factory::open(dir.path())?;
    assert_eq!(hash(&factory.ledger.envelope()?), hash(&approval));
    assert_eq!(factory.profile.request, approval["data"]);
    assert_eq!(summary["base"], approval["data"]["order"]["base"]);
    assert_eq!(summary["workId"], approval["data"]["order"]["workId"]);
    assert_eq!(
        summary["orderDigest"],
        approval["data"]["plan"]["orderDigest"]
    );
    let db = Connection::open_with_flags(
        dir.path().join("ledger.db"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    let mut stmt = db.prepare("SELECT event, state FROM audit ORDER BY version")?;
    let mut rows = stmt.query([])?;
    let mut history = Vec::new();
    while let Some(row) = rows.next()? {
        history.push((
            row.get(0)?,
            serde_json::from_slice(&row.get::<_, Vec<u8>>(1)?)?,
        ));
    }
    replay(requested.clone(), history.iter(), &factory, &summary)?;
    let missing = history.iter().filter(|(event, _)| event != "QUEUE");
    assert_eq!(
        replay(requested, missing, &factory, &summary)
            .unwrap_err()
            .to_string(),
        "Read"
    );
    Ok(())
}
