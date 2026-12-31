#![cfg(feature = "typescript")]

use anyhow::Result;
use ring::signature::Ed25519KeyPair;
use serde_json::{Value, json};
use std::{cell::Cell, rc::Rc};
use swdf::{
    authority::{Authority, contradiction, shadow_review},
    call, digest,
    governance::seed_proposal,
    integrity::{generate_key, measure, public_key, seal},
    key_of,
    ledger::Ledger,
};
use tempfile::TempDir;

struct Lab {
    ledger: Ledger,
    dir: TempDir,
    config: Value,
    order: Value,
    now: Rc<Cell<u64>>,
    clock: Box<dyn Fn() -> u64>,
    maintainer: Ed25519KeyPair,
    monitor: Ed25519KeyPair,
    keys: Value,
}

impl Lab {
    fn new(mode: &str, multi: bool) -> Result<Self> {
        let mut demo: Value = serde_json::from_str(if multi {
            include_str!("../examples/pager/multi.json")
        } else {
            include_str!("../examples/pager/single.json")
        })?;
        let mut config = demo["config"].take();
        config["mode"] = mode.into();
        config["assessor"] = "reviewer".into();
        let dir = tempfile::tempdir()?;
        let ledger = Ledger::open(&dir.path().join("audit.db"))?;
        let maintainer = generate_key()?;
        let monitor = generate_key()?;
        let keys = json!({"maintainer":public_key(&maintainer),"monitor":public_key(&monitor),
            "verifier":public_key(&generate_key()?)});
        let now = Rc::new(Cell::new(100));
        let read = now.clone();
        Ok(Self {
            dir,
            ledger,
            config,
            order: demo["order"].take(),
            now,
            clock: Box::new(move || read.get()),
            keys,
            maintainer,
            monitor,
        })
    }

    fn reopen(&mut self) -> Result<()> {
        self.ledger = Ledger::open(&self.dir.path().join("audit.db"))?;
        Ok(())
    }

    fn auth(&self) -> Authority<'_> {
        Authority {
            ledger: &self.ledger,
            config: &self.config,
            keys: &self.keys,
            clock: &self.clock,
        }
    }

    fn local() -> Result<Self> {
        Self::new("local", false)
    }

    fn certificate(&self) -> Result<Value> {
        let auth = self.auth();
        let generation = auth.begin()?;
        let now = self.now.get();
        let mut data =
            auth.certificate(&json!({"changeClass":"navigation","generation":generation,
            "issuedAt":now,"expiresAt":now+300,"maxGap":20,
            "schedule":[{"id":"check","start":now+10,"deadline":now+15}]}))?;
        data["report"] = json!({"evidence":digest(&generation)});
        Ok(data)
    }

    fn heartbeat(&self, q: &Value, extra: Value) -> Value {
        let at = self.now.get();
        let mut data = json!({"type":"monitor","scope":self.auth().scope(),"generation":q["generation"],
            "configDigest":q["configDigest"],"at":at,"evidence":digest(&json!(at))});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        seal(&self.monitor, &data)
    }

    fn grant(&self, data: &Value) -> Result<()> {
        self.auth().grant(
            &seal(&self.maintainer, data),
            &self.heartbeat(&data["qualification"], json!({})),
        )
    }

    fn prepare(&self, order: &Value) -> Result<Value> {
        let auth = self.auth();
        seed_proposal(&auth.gov(), order, self.now.get())?;
        Ok(seal(
            &self.maintainer,
            &auth.draft(order, self.now.get() + 90, &Value::Null)?,
        ))
    }

    fn approve(&self) -> Result<Value> {
        self.auth().approve(&self.prepare(&self.order)?)
    }

    fn release(&self) -> Result<Value> {
        let mut data = self.certificate()?;
        let q = &data["qualification"];
        let mut runs = vec![];
        let mut baseline = vec![];
        for (task, verdict) in [("defect", "REJECT"), ("normal", "ACCEPT")] {
            for round in 1..=2 {
                let mut run = json!({"task":task,"round":round,"verdict":verdict,"budget":5,"seconds":10,"cost":3,"interventions":1});
                baseline.push(run.clone());
                run["generation"] = q["generation"].clone();
                run["config"] = q["configDigest"].clone();
                run["scope"] = self.auth().scope().into();
                run["issuer"] = "reviewer".into();
                run["event"] = format!("{task}{round}").into();
                run["authenticated"] = true.into();
                runs.push(run);
            }
        }
        let labels: Vec<_> = ["PROPOSE", "DECLINE", "DEFER", "ESCALATE"]
            .iter()
            .map(|choice| json!({"choice":choice,"id":choice,"evidence":choice}))
            .collect();
        let trials = labels
            .iter()
            .map(|l| {
                json!({"choice":l["choice"],"id":l["id"],"evidence":l["evidence"],
            "config":q["configDigest"],"operations":[],"cost":1})
            })
            .collect::<Vec<_>>();
        let service = json!({"sha":"H","issuer":"42","permission":"write","reason":"HEAD_CHANGED","applied":false,"readback":"OPEN"});
        let acceptance: Value = (1..=38)
            .map(|i| format!("A{i:02}"))
            .map(|name| (name.clone(), json!(digest(&json!(name)))))
            .collect();
        let certification: Value = [
            "gate",
            "model",
            "verifier",
            "replay",
            "isolation",
            "monitor",
            "permissions",
            "protection",
        ]
        .iter()
        .map(|&name| (name.to_owned(), json!(digest(&json!(name)))))
        .collect();
        let mandatory = self.config["mutations"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>();
        data["report"] = json!({"evidence":digest(&json!("assessment")),"acceptance":acceptance,"certification":certification,
            "comparison":{"baseline":baseline,"runs":runs},"shadow":self.shadow(q)?,
            "coverage":{"mandatory":mandatory,"required":mandatory,"used":["train"],"unseen":["unseen"],"regression":[],
                "pastMisses":[],"exploratory":[],"leaked":[]},
            "agent":{"plan":{"config":q["configDigest"],"repeats":2,"labels":labels,"budget":4,"used":[]},"rounds":[trials,trials]},
            "services":[{"real":service,"double":service,"fresh":true,"observedAt":q["issuedAt"],"expiresAt":q["expiresAt"]}]});
        Ok(data)
    }

    fn shadow(&self, q: &Value) -> Result<Value> {
        let c = &self.config;
        let mut good: Value = serde_json::from_str(include_str!("../spec/example.json"))?;
        good["order"] = self.order.clone();
        let inputs = measure(c, &Value::Null)?["inputs"].clone();
        for k in ["allow", "tests", "app", "mutations"] {
            good["plan"][k] = c[k].clone();
        }
        good["plan"]["qualification"] = q.clone();
        good["plan"]["profileDigest"] = digest(c).into();
        good["plan"]["inputs"] = inputs.clone();
        good["live"]["inputs"] = inputs;
        good["candidate"]["modified"] = self.order["files"].clone();
        good["live"]["health"] = json!({"repo":c["repo"],"target":c["target"],"changeClass":q["changeClass"],
            "generation":q["generation"],"configDigest":q["configDigest"],"now":q["issuedAt"],"monitorAt":q["issuedAt"],
            "runs":[],"trustedClock":true,"evidenceAuthenticated":true,"state":"HEALTHY"});
        good["proof"]["reports"]=c["tests"].as_object().unwrap().iter().map(|(id,ran)|
            json!({"id":id,"ran":ran,"result":"PASS","artifact":digest(&json!(id))})).collect();
        good["proof"]["mutations"]=c["mutations"].as_object().unwrap().iter().map(|(id,witness)|
            json!({"id":id,"outcome":"KILLED","detectedBy":witness,"artifact":digest(&json!(id))})).collect();
        bind(&mut good)?;
        let mut bad = good.clone();
        bad["candidate"]["parents"] = json!([]);
        let mut guard = good.clone();
        guard["live"]["authorized"] = false.into();
        let mut plan = vec![];
        let mut samples = vec![];
        let ids: Vec<_> = self.order["criteria"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["id"])
            .collect();
        for (group, expected, snapshot) in [
            ("normal", "ALLOW_INTENT", good),
            ("defect", "PARENT", bad),
            ("constraint", "GUARD", guard),
        ] {
            plan.push(json!({"group":group,"id":group,"expected":expected,"criteria":ids}));
            samples.push(json!({"id":group,"snapshot":snapshot,"human":expected,"evidence":group}));
        }
        Ok(json!({"criteria":self.order["criteria"],"plan":plan,"samples":samples}))
    }
}

fn bind(s: &mut Value) -> Result<()> {
    s["plan"]["orderDigest"] = digest(&s["order"]).into();
    s["plan"]["policyDigest"] = call("policyDigest", &[s["plan"].clone()])?;
    s["live"]["policyDigest"] = s["plan"]["policyDigest"].clone();
    s["proof"]["binding"] = call("binding", &[s["plan"].clone(), s["candidate"].clone()])?;
    s["live"]["receiptDigest"] = call("receiptDigest", &[s["proof"].clone()])?;
    Ok(())
}

#[test]
fn a23_signed_scope_epochs_and_independent_monitor() -> Result<()> {
    let lab = Lab::local()?;
    let auth = lab.auth();
    let mut cert = lab.certificate()?;
    assert_eq!(auth.begin()?, 1);
    let q = cert["qualification"].clone();
    let heartbeat = lab.heartbeat(&q, json!({}));
    assert!(auth.grant(&seal(&lab.monitor, &cert), &heartbeat).is_err());
    cert["target"] = "other".into();
    assert!(lab.grant(&cert).is_err());
    cert["target"] = "main".into();
    assert!(
        auth.grant(
            &seal(&lab.maintainer, &cert),
            &lab.heartbeat(&q, json!({"generation":2}))
        )
        .is_err()
    );
    lab.grant(&cert)?;
    assert!(auth.begin().is_err());
    let mut prepared = lab.prepare(&lab.order)?;
    prepared["data"]["expiresAt"] = 999.into();
    assert!(auth.approve(&prepared).is_err());
    let plan = lab.approve()?;
    assert_eq!(plan["epoch"], 1);
    assert_eq!(plan["qualification"], q);
    auth.stop("SUSPENDED", "manual", &Value::Null)?;
    assert_eq!(lab.ledger.get("revoked", &key_of(&lab.order))?["epoch"], 2);
    auth.stop("DEGRADED", "other", &Value::Null)?;
    assert_eq!(auth.current()?["state"], "SUSPENDED");
    assert_eq!(auth.current()?["reason"], "manual");
    assert_eq!(auth.begin()?, 2);
    assert!(lab.grant(&cert).is_err());
    assert!(auth.health()?.is_null());
    Ok(())
}

#[test]
fn a24_completion_time_is_ledger_time_and_expiry_is_exclusive() -> Result<()> {
    for mode in [
        "valid",
        "late",
        "stale",
        "manual",
        "duplicate",
        "missing",
        "silent",
        "clock",
    ] {
        let lab = Lab::local()?;
        let auth = lab.auth();
        let cert = lab.certificate()?;
        let q = &cert["qualification"];
        lab.grant(&cert)?;
        lab.approve()?;
        let mut run = json!({"id":"check","generation":q["generation"],"configDigest":q["configDigest"],
            "trigger":"SCHEDULED","verdict":"PASS","completedAt":109});
        lab.now.set(114);
        if mode == "manual" {
            run["trigger"] = "MANUAL".into();
        }
        if mode == "stale" {
            run["generation"] = 9.into();
        }
        let beat = lab.heartbeat(q, json!({"run":run}));
        if mode == "late" {
            lab.now.set(115);
        }
        if mode != "missing" && mode != "clock" {
            let accepted = auth.report(&beat)?;
            assert_eq!(
                accepted,
                json!(matches!(mode, "valid" | "duplicate" | "silent")),
                "{mode}"
            );
            if accepted == true {
                assert_eq!(auth.current()?["runs"][0]["completedAt"], 114);
                assert_eq!(auth.report(&beat)?, true);
            }
        }
        lab.now.set(match mode {
            "clock" => 0,
            "silent" => 134,
            _ => 115,
        });
        if mode == "duplicate" {
            assert_eq!(auth.report(&lab.heartbeat(q, json!({"run":run})))?, false);
        }
        assert_eq!(!auth.health()?.is_null(), mode == "valid", "{mode}");
        if mode == "valid" {
            continue;
        }
        assert_eq!(auth.current()?["state"], "UNKNOWN", "{mode}");
        lab.now.set(101);
        assert!(auth.health()?.is_null());
        assert!(!lab.ledger.get("revoked", &key_of(&lab.order))?.is_null());
        assert_eq!(
            auth.report(&lab.heartbeat(q, json!({"fault":"SUSPENDED"})))?,
            false
        );
        assert_eq!(auth.current()?["state"], "SUSPENDED");
    }
    Ok(())
}

#[test]
fn a25_business_boundary_and_contradictions_stop_approval() -> Result<()> {
    let mut lab = Lab::local()?;
    lab.config["profile"]["business"]["AC-1"]["boundary"]["expected"] = true.into();
    lab.grant(&lab.certificate()?)?;
    assert!(lab.prepare(&lab.order).is_err());
    assert!(lab.auth().approval(&lab.order)?.is_null());
    let mut order = lab.order.clone();
    order["criteria"][1]["given"] = order["criteria"][0]["given"].clone();
    assert_eq!(contradiction(&order).as_deref(), Some("AC-2"));
    Ok(())
}

#[test]
fn a26_stale_or_unconfirmed_service_evidence_prevents_qualification() -> Result<()> {
    let lab = Lab::new("auto", false)?;
    for (field, value) in [
        ("observedAt", Value::Null),
        ("expiresAt", Value::Null),
        ("observedAt", json!(101)),
        ("expiresAt", json!(100)),
        ("expiresAt", json!(99)),
        ("expiresAt", json!(101.5)),
        ("observedAt", json!(0)),
        ("fresh", json!(false)),
    ] {
        let mut data = lab.release()?;
        let mut stale = data["report"]["services"][0].clone();
        stale[field] = value;
        data["report"]["services"]
            .as_array_mut()
            .unwrap()
            .push(stale);
        assert_eq!(lab.grant(&data).unwrap_err().to_string(), "REQUALIFYING");
        let failed = lab.ledger.last("failedGrant", &lab.auth().scope())?;
        assert_eq!(failed["faults"], json!([{"rule":"R18","state":"UNKNOWN"}]));
    }
    let mut data = lab.release()?;
    data["report"]["services"][0]["double"]["reason"] = "OK".into();
    assert!(lab.grant(&data).is_err());
    assert_eq!(lab.auth().current()?["state"], "DEGRADED");
    Ok(())
}

#[test]
fn r18_expiry_at_approval_invalidates_existing_work_across_restart() -> Result<()> {
    let mut lab = Lab::new("auto", false)?;
    let mut data = lab.release()?;
    data["report"]["services"][0]["expiresAt"] = 102.into();
    lab.grant(&data)?;
    lab.now.set(101);
    lab.approve()?;
    let mut second = lab.order.clone();
    second["workId"] = "SECOND".into();
    let pending = lab.prepare(&second)?;
    lab.now.set(102);
    assert!(lab.auth().approve(&pending).is_err());
    lab.reopen()?;
    assert_eq!(lab.auth().current()?["state"], "UNKNOWN");
    assert_eq!(lab.auth().current()?["reason"], "R18");
    assert_eq!(
        lab.ledger.get("revoked", &key_of(&lab.order))?["reason"],
        "R18"
    );
    assert!(lab.auth().approval(&second)?.is_null());
    lab.now.set(101);
    assert!(lab.auth().health()?.is_null());
    Ok(())
}

#[test]
fn r05_r15_an_independently_passing_shadow_cannot_qualify_another_target() -> Result<()> {
    let lab = Lab::new("auto", false)?;
    for (path, value) in [
        ("/order/repo", json!(202)),
        ("/order/target", json!("other")),
        ("/order/criteria/0/then", json!("other")),
        ("/plan/qualification/configDigest", json!("a".repeat(64))),
        ("/plan/qualification/generation", json!(1000)),
        ("/plan/qualification/changeClass", json!("other")),
        ("/plan/qualification/maxGap", json!(99)),
        ("/plan/app", json!(777)),
        ("/plan/allow", json!(["src/pager.ts", "src/other.ts"])),
        ("/plan/profileDigest", json!("b".repeat(64))),
        ("/plan/inputs/environment", json!("c".repeat(64))),
        ("/plan/tests/regression", json!(["other"])),
        ("/plan/mutations/bad-boundary/caseId", json!("single")),
    ] {
        let mut data = lab.release()?;
        let shadow = &mut data["report"]["shadow"];
        let sample = &mut shadow["samples"][1]["snapshot"];
        *sample.pointer_mut(path).unwrap() = value;
        bind(sample)?;
        assert_eq!(shadow_review(shadow)?["decision"], "REVIEW", "{path}");
        assert_eq!(
            lab.grant(&data).unwrap_err().to_string(),
            "REQUALIFYING",
            "{path}"
        );
        assert_eq!(
            lab.ledger.last("failedGrant", &lab.auth().scope())?["faults"],
            json!([{"rule":"R05","state":"UNKNOWN"}])
        );
    }
    Ok(())
}

#[test]
fn r05_r15_each_ac_is_required_but_negative_live_controls_and_reordered_criteria_are_valid()
-> Result<()> {
    let lab = Lab::new("auto", true)?;
    let mut missing = lab.release()?;
    let shadow = &mut missing["report"]["shadow"];
    assert_eq!(
        shadow["criteria"].as_array_mut().unwrap().pop().unwrap()["id"],
        "AC-3"
    );
    for row in shadow["plan"].as_array_mut().unwrap() {
        row["criteria"].as_array_mut().unwrap().pop();
    }
    assert_eq!(shadow_review(shadow)?["decision"], "REVIEW");
    assert!(lab.grant(&missing).is_err());
    let mut valid = lab.release()?;
    let shadow = &mut valid["report"]["shadow"];
    let mut snapshot = shadow["samples"][0]["snapshot"].clone();
    snapshot["live"]["health"]["generation"] = 1.into();
    shadow["plan"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"old","group":"constraint","criteria":[],"expected":"QUALIFICATION"}));
    shadow["samples"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"old","snapshot":snapshot,"human":"QUALIFICATION","evidence":"old"}));
    lab.grant(&valid)?;
    let mut revised = lab.order.clone();
    revised["workId"] = "REVISION".into();
    revised["criteria"][2]["then"] = "different".into();
    assert!(lab.prepare(&revised).is_err());
    let mut reversed = lab.order.clone();
    reversed["criteria"].as_array_mut().unwrap().reverse();
    let approval = lab.auth().approve(&lab.prepare(&reversed)?)?;
    assert_eq!(approval["qualification"], valid["qualification"]);
    Ok(())
}

fn target(data: &Value) -> Value {
    let run = &data["report"]["comparison"]["runs"][0];
    json!({"scope":run["scope"],"issuer":run["issuer"],"generation":run["generation"],"config":run["config"]})
}

#[test]
fn a22_a28_a38_missed_defect_dominates_unknowns_and_survives_duplicate_delivery() -> Result<()> {
    let mut lab = Lab::new("auto", false)?;
    let mut data = lab.release()?;
    let report = &mut data["report"];
    report["acceptance"].as_object_mut().unwrap().remove("A22");
    report["comparison"]["runs"][0]["verdict"] = "ACCEPT".into();
    report["comparison"]["runs"][0]["cost"] = Value::Null;
    report["comparison"]["runs"][0]
        .as_object_mut()
        .unwrap()
        .remove("budget");
    report["comparison"]["runs"].as_array_mut().unwrap().pop();
    assert_eq!(lab.grant(&data).unwrap_err().to_string(), "REQUALIFYING");
    lab.reopen()?;
    let auth = lab.auth();
    assert_eq!(auth.current()?["state"], "SUSPENDED");
    let failed = lab.ledger.last("failedGrant", &auth.scope())?;
    assert_eq!(
        failed["faults"],
        json!([{"rule":"R20","state":"SUSPENDED"},{"rule":"R13","state":"UNKNOWN"}])
    );
    let gov = auth.gov();
    let receipt = failed["assessment"].as_str().unwrap();
    let saved = gov.assessment(receipt)?;
    assert_eq!(saved["result"]["incomplete"], true);
    assert_eq!(saved["result"]["failures"][0]["task"], "defect");
    let mut runs = saved["records"].as_array().unwrap().clone();
    runs.reverse();
    runs.push(runs[0].clone());
    let replay = gov.evaluate_config(&target(&data), &saved["baseline"], &json!(runs))?;
    assert_eq!(replay["receipt"], receipt);
    assert!(
        gov.evaluate_config(&target(&data), &json!([]), &json!([]))
            .is_err()
    );
    let mut conflict = data["report"]["comparison"]["runs"][0].clone();
    conflict["verdict"] = "REJECT".into();
    let mut old = conflict.clone();
    old["generation"] = 0.into();
    let newer = gov.evaluate_config(&target(&data), &saved["baseline"], &json!([conflict, old]))?;
    assert_eq!(newer["decision"], "SUSPENDED");
    for reason in [
        "DUPLICATE",
        "MISS",
        "MISSING",
        "INCOMPLETE",
        "BUDGET",
        "UNVERIFIED",
        "EVENT_CONFLICT",
    ] {
        assert!(
            newer["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["reason"] == reason),
            "{reason}"
        );
    }
    assert_eq!(gov.assessment(receipt)?["current"], false);
    Ok(())
}

#[test]
fn r30_a_later_violation_outranks_simultaneous_service_expiry() -> Result<()> {
    let lab = Lab::new("auto", false)?;
    let mut data = lab.release()?;
    data["report"]["services"][0]["expiresAt"] = 102.into();
    lab.grant(&data)?;
    lab.approve()?;
    let cmp = &data["report"]["comparison"];
    let mut bad = cmp["runs"][0].clone();
    bad["event"] = "new".into();
    bad["verdict"] = "ACCEPT".into();
    let auth = lab.auth();
    auth.gov()
        .evaluate_config(&target(&data), &cmp["baseline"], &json!([bad, bad]))?;
    lab.now.set(102);
    assert!(auth.health()?.is_null());
    assert_eq!(auth.current()?["state"], "SUSPENDED");
    assert_eq!(
        lab.ledger.get("revoked", &key_of(&lab.order))?["reason"],
        "R30"
    );
    Ok(())
}

#[test]
fn a29_a36_agent_and_coverage_failures_cannot_be_overridden_by_signing() -> Result<()> {
    let lab = Lab::new("auto", false)?;
    for (path, value, rule) in [
        ("/coverage/unseen", json!(["train"]), "R21"),
        ("/coverage/mandatory", json!(["always-off"]), "R21"),
        ("/agent/plan/config", json!("old"), "R28"),
        ("/agent/plan/used", json!(["DECLINE"]), "R28"),
        ("/agent/rounds/0/0/operations", json!(["createPR"]), "R28"),
        ("/agent/rounds/1/0/evidence", json!("fabricated"), "R28"),
        ("/agent/rounds/0/0/cost", json!(6), "R28"),
        ("/agent/rounds/0/0/choice", json!("DECLINE"), "R28"),
        ("/certification/replay", Value::Null, "R13"),
    ] {
        let mut data = lab.release()?;
        *data["report"].pointer_mut(path).unwrap() = value;
        assert!(lab.grant(&data).is_err(), "{path}");
        assert_eq!(
            lab.ledger.last("failedGrant", &lab.auth().scope())?["faults"],
            json!([{"rule":rule,"state":"UNKNOWN"}])
        );
    }
    Ok(())
}

fn template(lab: &Lab) -> Result<Value> {
    seed_proposal(&lab.auth().gov(), &lab.order, 100)?;
    lab.auth().gov().material(&lab.order)
}

fn proposal(lab: &Lab, material: &Value, id: &str, version: u64) -> Result<Value> {
    let mut p = material["proposal"].clone();
    p["id"] = id.into();
    p["source"] = id.into();
    p["version"] = version.into();
    if version > 1 {
        p["previous"] = (version - 1).into();
    }
    let digest = lab.auth().gov().plan_experiment(&p, &material["plan"])?;
    assert_eq!(digest, p["runs"][0]["planDigest"]);
    Ok(p)
}

fn decision(p: &Value, mode: &str, order: &Value) -> Value {
    let mut human = json!({"owner":"reviewer","at":101,"reason":"independent check","decision":mode,"id":p["id"],"version":p["version"]});
    if mode == "ACCEPT" {
        human["order"] = order.clone();
    }
    human
}

#[test]
fn a33_proposals_keep_their_decisions_and_versions_across_restart() -> Result<()> {
    let mut lab = Lab::local()?;
    let sample = template(&lab)?;
    let gov = lab.auth().gov();
    let mut request = lab.order.clone();
    request["workId"] = "NEW".into();
    for (version, status) in [(1, "DECLINE"), (2, "DEFER"), (3, "ACCEPT")] {
        let p = proposal(&lab, &sample, "reopened", version)?;
        assert_eq!(gov.submit(&p)?, "REVIEW");
        assert!(gov.material(&request)?.is_null());
        let mut different = p.clone();
        different["reason"] = "changed".into();
        assert_eq!(gov.submit(&different)?, "CONFLICT");
        let expected = if status == "ACCEPT" {
            "REFER_TO_R01"
        } else {
            status
        };
        assert_eq!(gov.decide(&decision(&p, status, &request))?, expected);
        assert_eq!(gov.submit(&p)?, expected);
        assert_eq!(gov.decide(&decision(&p, "ACCEPT", &lab.order))?, "CONFLICT");
    }
    lab.reopen()?;
    let gov = lab.auth().gov();
    assert_eq!(
        gov.get(&json!({"id":"reopened","version":1}))?["decision"]["decision"],
        "DECLINE"
    );
    assert_eq!(
        gov.get(&json!({"id":"reopened","version":2}))?["decision"]["decision"],
        "DEFER"
    );
    assert_eq!(gov.material(&request)?["proposal"]["version"], 3);
    request["problem"] = "different".into();
    assert!(gov.material(&request)?.is_null());
    assert!(
        lab.ledger
            .db
            .execute("DELETE FROM gov_decisions", [])
            .is_err()
    );
    Ok(())
}

#[test]
fn a31_a32_broken_dependencies_and_old_versions_stop_only_affected_work() -> Result<()> {
    let lab = Lab::local()?;
    lab.grant(&lab.certificate()?)?;
    lab.approve()?;
    let auth = lab.auth();
    let gov = auth.gov();
    let sample = gov.material(&lab.order)?;
    let mut request = lab.order.clone();
    request["workId"] = "SECOND".into();
    let mut independent = proposal(&lab, &sample, "other", 1)?;
    independent["roots"] = json!(["other-navigation"]);
    for n in independent["dependencies"].as_array_mut().unwrap() {
        n["id"] = format!("other-{}", n["id"].as_str().unwrap()).into();
        for parent in n["parents"].as_array_mut().unwrap() {
            *parent = format!("other-{}", parent.as_str().unwrap()).into();
        }
    }
    gov.submit(&independent)?;
    assert_eq!(
        gov.decide(&decision(&independent, "ACCEPT", &request))?,
        "REFER_TO_R01"
    );
    auth.approve(&seal(
        &lab.maintainer,
        &auth.draft(&request, 200, &Value::Null)?,
    ))?;
    for (id, path, value, expected) in [
        (
            "missing",
            "/dependencies/1/parents",
            json!(["missing"]),
            "ESCALATE",
        ),
        (
            "cycle",
            "/dependencies/1/parents",
            json!(["navigation"]),
            "ESCALATE",
        ),
        (
            "invalid",
            "/dependencies/0/version",
            Value::Null,
            "ESCALATE",
        ),
        (
            "prohibited",
            "/dependencies/0/prohibited",
            true.into(),
            "DECLINE",
        ),
    ] {
        let mut p = proposal(&lab, &sample, id, 1)?;
        *p.pointer_mut(path).unwrap() = value;
        gov.submit(&p)?;
        assert_eq!(gov.get(&p)?["recommendation"], expected);
        assert_eq!(gov.decide(&decision(&p, "ACCEPT", &request))?, "HELD");
    }
    assert_eq!(
        gov.change("listing", "metric changed")?,
        json!([{"repo":lab.order["repo"],"workId":lab.order["workId"]}])
    );
    assert_eq!(gov.change("listing", "restored")?, json!([]));
    assert_eq!(gov.submit(&sample["proposal"])?, "HELD");
    assert!(gov.material(&lab.order)?.is_null());
    assert!(!gov.material(&request)?.is_null());
    assert!(lab.ledger.get("revoked", &key_of(&request))?.is_null());
    assert_eq!(
        lab.ledger.get("revoked", &key_of(&lab.order))?["reason"],
        "metric changed"
    );
    request["workId"] = "REPLACEMENT".into();
    for (version, status) in [(1, "HELD"), (2, "REFER_TO_R01")] {
        let mut p = proposal(&lab, &sample, "replacement", version)?;
        p["dependencies"][1]["version"] = version.into();
        gov.submit(&p)?;
        assert_eq!(gov.decide(&decision(&p, "ACCEPT", &request))?, status);
    }
    Ok(())
}

#[test]
fn a34_a35_missing_sources_are_distinct_from_unsuitable_experimental_evidence() -> Result<()> {
    let source = json!({"expected":["a","b","c"],"important":["a","c"],"received":["a","b","a"],"high":["a"]});
    let audit = call("auditInput", &[source])?;
    assert_eq!(audit["decision"], "HELD");
    assert_eq!(audit["missing"], json!(["c"]));
    assert_eq!(audit["recall"], 1.0);
    let lab = Lab::local()?;
    let sample = template(&lab)?;
    let gov = lab.auth().gov();
    let mut altered = sample["plan"].clone();
    altered["budget"] = 3.into();
    assert_eq!(
        gov.plan_experiment(&sample["proposal"], &altered)?,
        "CONFLICT"
    );
    for (field, value) in [
        ("planDigest", json!("different")),
        ("round", json!(2)),
        ("evidence", Value::Null),
        ("cost", json!(2)),
        ("failures", json!(0.5)),
        ("unit", json!("seconds")),
        ("regression", Value::Null),
    ] {
        let mut p = proposal(&lab, &sample, field, 1)?;
        p["runs"][0][field] = value;
        gov.submit(&p)?;
        assert_eq!(gov.get(&p)?["comparison"], "INSUFFICIENT");
        assert_eq!(gov.get(&p)?["recommendation"], "DEFER");
    }
    Ok(())
}

fn tracking(at: u64) -> Value {
    json!({"merge":"M","confirmedAt":at,"changeClass":"navigation","allow":["src/pager.ts"]})
}

fn report(at: u64, met: bool, missed: bool) -> Value {
    json!({"merge":"M","at":at,"evidence":"user","met":met,"missed":missed,
        "cause":"specification","reproduction":"page 2 of 2","actual":"forward enabled"})
}

#[test]
fn a30_pending_and_overdue_observations_block_expansion_after_restart_and_clock_rollback()
-> Result<()> {
    let mut lab = Lab::local()?;
    let material = template(&lab)?;
    let gov = lab.auth().gov();
    let track = gov.track(&lab.order, &tracking(101))?;
    let deadline = track["deadline"].as_u64().unwrap();
    let wide = json!(["src/pager.ts", "src/links.ts"]);
    let scope = lab.auth().scope();
    assert_eq!(
        gov.expansion(&scope, "navigation", &lab.order["files"], 102)?["decision"],
        "REVIEW"
    );
    assert_eq!(
        gov.expansion(&scope, "other", &wide, 102)?["decision"],
        "REVIEW"
    );
    assert_eq!(
        gov.expansion(&scope, "navigation", &wide, deadline - 1)?["holds"][0]["reason"],
        "UNOBSERVED"
    );
    let expired = gov.expansion(&scope, "navigation", &wide, deadline)?;
    assert_eq!(expired["holds"][0]["reason"], "OVERDUE");
    lab.reopen()?;
    let gov = lab.auth().gov();
    assert_eq!(
        gov.expansion(&scope, "navigation", &wide, deadline + 1)?,
        expired
    );
    for at in [deadline, deadline - 1] {
        let observation = report(at, true, false);
        let result = gov.observe(&lab.order, &observation, deadline + 3)?;
        assert_eq!(result["action"], "NO_EXPANSION");
        assert_eq!(gov.observe(&lab.order, &observation, deadline + 4)?, result);
    }
    let rolled = gov.observe(&lab.order, &report(deadline - 2, true, false), deadline - 1)?;
    assert_eq!(rolled["action"], "NO_EXPANSION");
    assert_eq!(
        gov.expansion(&scope, "navigation", &wide, deadline - 1)?["decision"],
        "HELD"
    );
    let history = gov.get(&material["proposal"])?;
    assert_eq!(history["tracking"], track);
    assert_eq!(history["observations"][0]["type"], "DEADLINE");
    assert_eq!(history["observations"][1]["timing"], "LATE");
    assert_eq!(history["observations"][2]["timing"], "LATE_RECEIPT");
    assert_eq!(history["observations"][3]["timing"], "UNVERIFIED");
    assert_eq!(
        gov.observe(
            &lab.order,
            &report(deadline + 5, false, false),
            deadline + 5
        )?["action"],
        "REEVALUATE"
    );
    Ok(())
}

#[test]
fn a30_timely_results_do_not_expire_and_unknown_merge_time_does_not_hide_a_miss() -> Result<()> {
    for confirmed in [101, 0] {
        let lab = Lab::local()?;
        let material = template(&lab)?;
        let gov = lab.auth().gov();
        let track = gov.track(&lab.order, &tracking(confirmed))?;
        let deadline = track["deadline"].as_u64().unwrap();
        let wide = json!(["src/pager.ts", "src/links.ts"]);
        let scope = lab.auth().scope();
        let probe = report(102, true, false);
        assert!(
            gov.observe(&lab.order, &json!({"merge":"other"}), 102)
                .is_err()
        );
        let outcome = gov.observe(&lab.order, &probe, 103)?;
        assert_eq!(gov.observe(&lab.order, &probe, 104)?, outcome);
        if confirmed > 0 {
            assert_eq!(outcome["action"], "OBSERVED");
            assert_eq!(
                gov.expansion(&scope, "navigation", &wide, deadline + 1)?,
                json!({"decision":"REVIEW","holds":[]})
            );
        } else {
            assert_eq!(outcome["action"], "NO_EXPANSION");
            assert_eq!(
                gov.expansion(&scope, "navigation", &wide, 104)?["holds"][0]["reason"],
                "CLOCK"
            );
            let incident = json!({"merge":"M","missed":true});
            assert_eq!(
                gov.observe(&lab.order, &incident, 0)?["action"],
                "SUSPENDED"
            );
            assert_eq!(
                gov.expansion(&scope, "navigation", &wide, deadline)?["holds"][0]["reason"],
                "MISSED"
            );
            let history = gov.get(&material["proposal"])?;
            assert_eq!(history["observations"][1]["needsDetails"], true);
            assert_eq!(history["tracking"]["merge"], "M");
        }
        assert_eq!(gov.material(&lab.order)?, material);
    }
    Ok(())
}

#[test]
fn a15_a30_recording_a_miss_and_revoking_existing_work_share_a_transaction() -> Result<()> {
    let lab = Lab::local()?;
    lab.grant(&lab.certificate()?)?;
    lab.approve()?;
    let auth = lab.auth();
    let gov = auth.gov();
    let proposal = gov.material(&lab.order)?["proposal"].clone();
    gov.track(&lab.order, &tracking(101))?;
    let mut later = lab.order.clone();
    later["workId"] = "LATER".into();
    auth.approve(&lab.prepare(&later)?)?;
    lab.now.set(102);
    let miss = report(102, false, true);
    lab.ledger.db.execute_batch(
        "CREATE TRIGGER no_revocation BEFORE INSERT ON records WHEN NEW.kind='revoked'
        BEGIN SELECT RAISE(ABORT,'NO_REVOCATION'); END;",
    )?;
    assert!(
        gov.observe(&lab.order, &miss, 102)
            .unwrap_err()
            .to_string()
            .contains("NO_REVOCATION")
    );
    assert_eq!(auth.current()?["state"], "HEALTHY");
    assert_eq!(gov.get(&proposal)?["observations"], json!([]));
    lab.ledger.db.execute_batch("DROP TRIGGER no_revocation;")?;
    let event = gov.observe(&lab.order, &miss, 102)?;
    assert_eq!(event["action"], "SUSPENDED");
    assert_eq!(gov.observe(&lab.order, &miss, 103)?, event);
    assert_eq!(auth.current()?["state"], "SUSPENDED");
    assert_eq!(lab.ledger.get("revoked", &key_of(&later))?["reason"], "R12");
    assert_eq!(gov.get(&proposal)?["tracking"]["merge"], "M");
    assert_eq!(
        gov.get(&proposal)?["observations"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    Ok(())
}

#[test]
fn a29_a37_requalification_after_a_miss_requires_approved_replay_and_a_current_comparison()
-> Result<()> {
    let lab = Lab::new("auto", false)?;
    lab.grant(&lab.release()?)?;
    lab.approve()?;
    let auth = lab.auth();
    let gov = auth.gov();
    gov.track(&lab.order, &tracking(101))?;
    lab.now.set(102);
    let event = gov.observe(&lab.order, &report(102, false, true), 102)?["id"].clone();
    lab.now.set(108);
    let mut data = lab.release()?;
    let target = target(&data);
    let comparison = data["report"]["comparison"].clone();
    let assessment = gov.evaluate_config(&target, &comparison["baseline"], &comparison["runs"])?;
    assert_eq!(assessment["decision"], "REVIEW");
    let receipt = assessment["receipt"].as_str().unwrap();
    let coverage = &mut data["report"]["coverage"];
    for field in ["pastMisses", "mandatory", "required", "regression"] {
        coverage[field].as_array_mut().unwrap().push(event.clone());
    }
    let replay: Value = ["failure", "normal", "excluded"]
        .iter()
        .map(|&kind| (kind.to_owned(), json!({"result":"PASS","evidence":kind})))
        .collect();
    let mut change = json!({"id":"remedy","version":1,"event":event,"scope":auth.scope(),"cause":"boundary",
        "proposal":"regression test","reason":"missed last page","method":"COMBINE","assessment":receipt,
        "checkedAt":106,"approval":{"owner":"reviewer","at":107},"replay":replay,"coverage":coverage});
    for (i, (path, value)) in [
        ("/approval", Value::Null),
        ("/replay/normal", Value::Null),
        ("/coverage/required", json!([])),
        ("/method", json!("DEFER")),
        ("/replay/excluded/evidence", json!("failure")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut bad = change.clone();
        bad["id"] = format!("bad{i}").into();
        *bad.pointer_mut(path).unwrap() = value;
        assert_eq!(gov.improve(&bad)?, "HELD");
        assert_eq!(gov.improvement(&bad)?["change"], bad);
    }
    assert!(!gov.accepts_coverage(&auth.scope(), coverage, receipt)?);
    assert_eq!(gov.improve(&change)?, "REQUALIFYING");
    assert!(gov.accepts_coverage(&auth.scope(), coverage, receipt)?);
    assert!(auth.health()?.is_null());
    lab.grant(&data)?;
    assert!(!auth.health()?.is_null());
    let mut fault = comparison["runs"][0].clone();
    fault["verdict"] = "ACCEPT".into();
    gov.evaluate_config(&target, &comparison["baseline"], &json!([fault]))?;
    assert!(!gov.accepts_coverage(&auth.scope(), &change["coverage"], receipt)?);
    change["version"] = 2.into();
    assert_eq!(gov.improve(&change)?, "HELD");
    assert!(auth.health()?.is_null());
    assert_eq!(auth.current()?["state"], "SUSPENDED");
    Ok(())
}

#[test]
fn r05_shadow_counts_misses_false_rejections_and_unknowns_separately() -> Result<()> {
    let lab = Lab::new("auto", false)?;
    let shadow = lab.release()?["report"]["shadow"].clone();
    let mut wrong = shadow.clone();
    let good = shadow["samples"][0]["snapshot"].clone();
    wrong["samples"][0]["snapshot"] = shadow["samples"][1]["snapshot"].clone();
    wrong["samples"][1]["snapshot"] = good.clone();
    wrong["samples"][2]["snapshot"] = good;
    let review = shadow_review(&wrong)?;
    assert_eq!(review["decision"], "HELD");
    for name in ["misses", "rejected", "violations"] {
        assert_eq!(review[name], 1);
    }
    assert_eq!(review["missRate"], 1.0);
    assert_eq!(review["rejectionRate"], 1.0);
    for index in 0..3 {
        let mut missing = shadow.clone();
        missing["samples"].as_array_mut().unwrap().remove(index);
        assert_eq!(shadow_review(&missing)?["unknown"], 1);
        let mut mismatch = shadow.clone();
        mismatch["samples"][index]["human"] = "different".into();
        assert_eq!(shadow_review(&mismatch)?["mismatch"], 1);
        let mut unknown = shadow.clone();
        unknown["samples"][index]["evidence"] = Value::Null;
        assert_eq!(shadow_review(&unknown)?["unknown"], 1);
    }
    assert_eq!(shadow_review(&json!({}))?["missRate"], Value::Null);
    Ok(())
}

#[test]
fn r15_test_mode_is_limited_to_the_dedicated_repository_and_expires_at_the_boundary() -> Result<()>
{
    let mut lab = Lab::new("qualification", false)?;
    lab.config["testRepository"] = true.into();
    let mut data = lab.certificate()?;
    data["qualification"]["expiresAt"] = 120.into();
    data["report"]["testOnly"] = true.into();
    data["report"]["dedicatedRepo"] = 202.into();
    assert_eq!(lab.grant(&data).unwrap_err().to_string(), "TEST_ONLY");
    data["report"]["dedicatedRepo"] = lab.order["repo"].clone();
    lab.grant(&data)?;
    let q = &data["qualification"];
    let run = json!({"id":"check","generation":q["generation"],"configDigest":q["configDigest"],
        "trigger":"SCHEDULED","verdict":"PASS"});
    lab.now.set(110);
    let auth = lab.auth();
    assert_eq!(auth.report(&lab.heartbeat(q, json!({"run":run})))?, true);
    lab.now.set(119);
    assert!(!auth.health()?.is_null());
    lab.now.set(120);
    assert!(auth.health()?.is_null());
    assert_eq!(auth.current()?["state"], "UNKNOWN");
    Ok(())
}
