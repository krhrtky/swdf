use crate::{
    authority::{Authority, contradiction},
    call,
    candidate::Candidate,
    digest,
    github::Github,
    github_rest::{Broker, Rest},
    integrity::*,
    key_of,
    ledger::Ledger,
    order,
    verifier::Review,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, rc::Rc};

pub trait Services {
    fn now(&self) -> u64;
    fn authorize(&self, principal: &str, id: &str) -> Result<bool>;
    fn reserve(&self, payment: &Value) -> Result<bool>;
    fn continuity(&self, audit_ref: &str, operation: &str) -> Result<bool>;
}

pub struct Factory {
    pub ledger: Ledger,
    pub(crate) config: Value,
    pub(crate) keys: Value,
    pub(crate) candidate: Candidate,
    pub(crate) github: Box<dyn Github>,
    pub(crate) review: Box<dyn Review>,
    pub(crate) services: Rc<dyn Services>,
    clock: Box<dyn Fn() -> u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Admission {
    Explicit,
    Queued,
    Delegated,
}

pub(crate) struct AdmissionCheck<'a> {
    order: &'a Value,
    source: Admission,
    approval: Value,
    remote: Result<()>,
}

pub struct Prepared {
    job: Value,
    kind: String,
    remote: Value,
}

#[derive(Debug)]
struct QualificationLost;

impl std::fmt::Display for QualificationLost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QUALIFICATION")
    }
}

fn id(job: &Value) -> Result<&str> {
    job["id"].as_str().context("STATE")
}
fn num(v: &Value) -> Result<u64> {
    v.as_u64().context("STATE")
}
fn waiting(approval: &Value, order: &Value) -> Value {
    if approval["data"]["order"] != *order {
        return json!({"result":"KEY_CONFLICT"});
    }
    json!({"result":{"phase":"WAIT","auditRef":null}})
}

fn result(job: &Value) -> Value {
    json!({"phase":job["phase"],"auditRef":job["auditRef"]})
}
fn terminal(job: &Value) -> bool {
    matches!(job["phase"].as_str(), Some("HELD" | "INCIDENT" | "MERGED"))
}
fn reason(error: &anyhow::Error) -> String {
    let code = error.to_string();
    if (2..=64).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    {
        code
    } else {
        "EXECUTION".into()
    }
}
fn check(error: Value) -> Result<()> {
    if !error.is_null() {
        bail!("{}", error.as_str().unwrap_or("INVALID"))
    }
    Ok(())
}
fn operation(job: &Value) -> Result<String> {
    Ok(format!(
        "{}/{}",
        id(job)?,
        job["pending"].as_str().context("STATE")?
    ))
}
fn extend(value: &Value, fields: Value) -> Value {
    let mut data = value.clone();
    data.as_object_mut()
        .expect("internal record")
        .extend(fields.as_object().expect("internal fields").clone());
    data
}

impl Factory {
    pub fn open(
        dir: &Path,
        config: Value,
        keys: Value,
        broker: Box<dyn Broker>,
        review: Box<dyn Review>,
        services: Rc<dyn Services>,
    ) -> Result<Self> {
        ensure!(
            dir.is_absolute() && matches!(config["mode"].as_str(), Some("qualification" | "auto")),
            "DEPLOYMENT"
        );
        let github = Box::new(Rest::new(dir, &config, broker)?);
        let candidate = Candidate::new(dir, &config)?;
        Self::connect(config, keys, candidate, github, review, services)
    }

    pub(crate) fn connect(
        config: Value,
        keys: Value,
        candidate: Candidate,
        github: Box<dyn Github>,
        review: Box<dyn Review>,
        services: Rc<dyn Services>,
    ) -> Result<Self> {
        validate_keys(&keys)?;
        let vault = Path::new(config["runtime"]["vault"].as_str().context("DEPLOYMENT")?);
        ensure!(vault.is_absolute() && github.identifies(&config), "MODE");
        let ledger = Ledger::open(vault)?;
        let timer = services.clone();
        let this = Self {
            ledger,
            config,
            keys,
            github,
            candidate,
            review,
            services,
            clock: Box::new(move || timer.now()),
        };
        this.auth().initialize()?;
        Ok(this)
    }

    pub fn auth(&self) -> Authority<'_> {
        Authority {
            ledger: &self.ledger,
            config: &self.config,
            keys: &self.keys,
            clock: &self.clock,
        }
    }
    pub fn client(&self) -> Client<'_> {
        Client(self)
    }

    fn outside(&self) -> Result<()> {
        ensure!(self.ledger.db.is_autocommit(), "OPEN_TRANSACTION");
        Ok(())
    }

    fn local(&self, order: &Value, job: &Value) -> Result<Value> {
        let auth = self.auth();
        let approval = auth.signed_approval(order)?;
        ensure!(&approval["order"] == order, "UNAPPROVED");
        if approval["start"] == "onApproval" {
            let ready = self.ledger.get("individualReady", &key_of(order))?;
            ensure!(
                ready["approval"] == digest(&approval) && ready["orderDigest"] == digest(order),
                "NOT_QUEUED"
            );
            ensure!(!auth.gov().superseded(order)?, "SUPERSEDED");
            ensure!(
                ready["targetVersion"]
                    == self.ledger.last("targetEvidence", &auth.scope())?["version"],
                "BASE_MISMATCH"
            );
        }
        let plan = &approval["plan"];
        ensure!(
            approval["mode"] == self.config["mode"]
                && digest(&self.config) == plan["profileDigest"],
            "POLICY"
        );
        let material = auth.gov().material(order)?;
        ensure!(!material.is_null(), "MATERIAL");
        let measured = measure(&self.config, &material)?;
        ensure!(
            measured["configDigest"] == plan["qualification"]["configDigest"]
                && measured["inputs"] == plan["inputs"]
                && measured["revision"] == approval["revision"],
            "STALE"
        );
        check(call("checkPlan", &[order.clone(), plan.clone()])?)?;
        let mut deadline = num(&approval["expiresAt"])?;
        if !job.is_null() {
            let runtime = &self.config["runtime"];
            let attempt = num(&job["attempt"])?;
            let cost = num(&job["cost"])?;
            ensure!(
                job["policyDigest"] == plan["policyDigest"]
                    && job["orderDigest"] == digest(order)
                    && attempt.checked_mul(num(&runtime["cap"])?) == Some(cost)
                    && cost <= num(&runtime["budget"])?
                    && attempt <= 3,
                "BUDGET"
            );
            deadline = deadline.min(num(&job["deadline"])?);
        }
        let live = auth.health()?;
        ensure!(!live.is_null(), QualificationLost);
        ensure!(
            live["q"] == plan["qualification"] && live["snapshot"]["state"] == "HEALTHY",
            "QUALIFICATION"
        );
        ensure!(
            self.ledger.get("revoked", &key_of(order))?.is_null(),
            "REVOKED"
        );
        let now = num(&live["snapshot"]["now"])?;
        if approval["type"] == "delegatedApproval" {
            crate::autonomy::verify_approval(
                &auth,
                &self.ledger.get("approval", &key_of(order))?,
                now,
            )?;
        }
        ensure!(now > 0 && now < deadline, "DEADLINE");
        Ok(
            json!({"plan":plan,"healthRef":live["ref"],"health":live["snapshot"],"now":now,"expiresAt":deadline,
            "inputs":measured["inputs"],"authorized":matches!(approval["mode"].as_str(),Some("local"|"qualification"|"auto"))}),
        )
    }

    fn existing(&self, order: &Value) -> Result<Value> {
        let job = self.ledger.load(&key_of(order))?;
        if job.is_null() {
            return Ok(json!("NEW"));
        }
        let row = extend(
            &job["order"],
            json!({"orderDigest":job["orderDigest"],"result":result(&job)}),
        );
        call("lookup", &[order.clone(), json!([row])])
    }

    pub fn admit(&self, raw: &str) -> Result<Value> {
        self.admit_as(raw, false)
    }

    pub(crate) fn admit_as(&self, raw: &str, delegated: bool) -> Result<Value> {
        let Some(order) = order::parse(raw) else {
            return Ok(json!({"result":"INVALID_ORDER"}));
        };
        self.outside()?;
        let found = self.existing(&order)?;
        if found != "NEW" {
            return Ok(json!({"result":found}));
        }
        let key = key_of(&order);
        let approval = self.ledger.get("approval", &key)?;
        if !delegated && approval["data"]["start"] == "onApproval" {
            return Ok(waiting(&approval, &order));
        }
        let remote = if contradiction(&order).is_none() && !approval.is_null() {
            self.github.admit(&order)
        } else {
            Ok(())
        };
        let source = if delegated {
            Admission::Delegated
        } else {
            Admission::Explicit
        };
        self.commit_admission(AdmissionCheck {
            order: &order,
            source,
            approval,
            remote,
        })
    }

    pub(crate) fn read_queued<'a>(&self, order: &'a Value) -> Result<AdmissionCheck<'a>> {
        self.outside()?;
        let approval = self.ledger.get("approval", &key_of(order))?;
        ensure!(
            approval["data"]["start"] == "onApproval" && approval["data"]["order"] == *order,
            "NOT_QUEUED"
        );
        let remote = self
            .refresh_target(order)
            .and_then(|_| self.github.admit(order));
        Ok(AdmissionCheck {
            order,
            source: Admission::Queued,
            approval,
            remote,
        })
    }

    fn admission_conditions(
        &self,
        order: &Value,
        queued: bool,
        remote: Result<()>,
    ) -> Result<Option<Value>> {
        let scope = self.auth().scope();
        let key = key_of(order);
        let active = !self.ledger.active(&scope)?.is_null();
        ensure!(contradiction(order).is_none(), "CONTRADICTION");
        if !queued {
            ensure!(!active, "OVERLAP");
            remote?;
            return self.local(order, &Value::Null).map(Some);
        }
        let live = self.local(order, &Value::Null)?;
        let available =
            remote.is_ok() && self.ledger.last("targetEvidence", &scope)?["base"] == order["base"];
        if self.ledger.last("individualProbe", &key)? != available {
            self.ledger
                .append("individualProbe", &key, &json!(available))?;
        }
        if let Err(error) = remote {
            return match reason(&error).as_str() {
                "REF" => bail!("BASE_MISMATCH"),
                "EXISTING_WORK" => bail!("EXISTING_WORK"),
                _ => Ok(None),
            };
        }
        if !available
            || active
            || !self.ledger.last("slot", &scope)?["key"].is_null()
            || self.ledger.individual_queue(&scope)?[0]["key"] != key
        {
            return Ok(None);
        }
        Ok(Some(live))
    }

    pub(crate) fn commit_admission(&self, check: AdmissionCheck<'_>) -> Result<Value> {
        let AdmissionCheck {
            order,
            source,
            approval,
            remote,
        } = check;
        let key = key_of(order);
        let queued = source == Admission::Queued;
        let delegated = source == Admission::Delegated;
        self.ledger.atomic(|| {
            let previous=self.existing(order)?;
            if previous!="NEW" {
                return Ok(json!({"result":previous}));
            }
            let current=self.ledger.get("approval",&key)?;
            if source==Admission::Explicit && current["data"]["start"]=="onApproval" {
                return Ok(waiting(&current,order));
            }
            ensure!(current==approval,"STALE_APPROVAL");
            let auth=self.auth();
            if queued {
                let ready=self.ledger.get("individualReady",&key)?;
                let signed=auth.signed_approval(order)?;
                ensure!(signed["start"]=="onApproval" && signed["order"]==*order
                    && ready["orderDigest"]==digest(order) && ready["approval"]==digest(&signed)
                    && self.ledger.get("assignment",&key)?.is_null(), "NOT_QUEUED");
            } else {
                crate::autonomy::admission(&auth,&key,delegated)?;
            }
            let base=json!({
                "id":key, "order":order, "orderDigest":digest(order), "owner":1, "cost":0,
                "approvalSource":if delegated {"delegation"} else {"individual"},
                "attempt":0, "done":[], "failures":[], "priorFailures":[], "pending":null
            });
            let live=match self.admission_conditions(order,queued,remote) {
                Ok(Some(value))=>value,
                Ok(None)=>return Ok(waiting(&current,order)),
                Err(e)=>{
                    let why=reason(&e);
                    if queued {auth.revoke(order,&why)?;}
                    let evidence=json!({
                        "rule":if queued {"R39"} else {"R01"},
                        "conflict":contradiction(order), "decision":"REVIEW_AND_REAPPROVE"
                    });
                    let held=self.ledger.save(
                        &Value::Null,extend(&base,json!({"phase":"HELD","reason":why})),
                        "REFUSED",(self.clock)(),evidence)?;
                    return Ok(json!({"result":result(&held)}));
                }
            };
            let now=num(&live["now"])?;
            let plan=&live["plan"];
            let fields=json!({
                "phase":"ADMITTED", "started":now, "deadline":(now+1800).min(num(&live["expiresAt"])?),
                "policyDigest":plan["policyDigest"], "epoch":plan["epoch"],
                "generation":plan["qualification"]["generation"], "changeClass":plan["qualification"]["changeClass"],
                "allow":plan["allow"], "remaining":self.config["runtime"]["budget"]
            });
            let job=self.ledger.save(&Value::Null,extend(&base,fields),"ADMIT",now,json!({}))?;
            Ok(json!({"job":job}))
        })
    }

    pub fn submit(&self, raw: &str) -> Result<Value> {
        let admitted = self.admit(raw)?;
        if admitted["job"].is_null() {
            return Ok(admitted["result"].clone());
        }
        self.drive(&admitted["job"])
    }

    fn checked_transaction(&self, action: impl FnOnce() -> Result<Value>) -> Result<Value> {
        // A failed health check has already revoked the generation. A second clock read
        // cannot reproduce a transient lapse if we roll that decision back.
        self.ledger.atomic(|| match action() {
            Err(e) if e.is::<QualificationLost>() => Ok(Err(e)),
            other => other.map(Ok),
        })?
    }

    fn change(&self, job: &Value, action: impl FnOnce() -> Result<Value>) -> Result<Value> {
        self.checked_transaction(|| {
            if !self.ledger.current(job)? || terminal(job) {
                return Ok(Value::Null);
            }
            action()
        })
    }
    pub(crate) fn hold(&self, job: &Value, why: &str, rule: &str, details: Value) -> Result<Value> {
        self.change(job, || {
            ensure!(job["pending"].is_null(), "RECONCILE_ONLY");
            self.auth().revoke(&job["order"], why)?;
            self.ledger.save(
                job,
                json!({"phase":"HELD","reason":why,"ciWait":null}),
                "STOP",
                (self.clock)(),
                extend(
                    &details,
                    json!({"rule":rule,"decision":"REVIEW_AND_REAPPROVE"}),
                ),
            )
        })
    }

    pub fn build(&self, job: &Value, failures: &Value, details: &Value) -> Result<Value> {
        self.outside()?;
        let order = &job["order"];
        let runtime = &self.config["runtime"];
        let reserve = || -> Result<Value> {
            let live = self.checked_transaction(|| self.local(order, job))?;
            let preflight = if job["attempt"] == 0 {
                self.candidate.preflight(order, &live["plan"])?
            } else {
                Value::Null
            };
            let automatic = !self.ledger.get("individualReady", id(job)?)?.is_null();
            if automatic {
                ensure!(
                    self.refresh_target(order)?["base"] == order["base"],
                    "BASE_MISMATCH"
                );
            }
            self.change(job,||{
                let current=self.local(order,job)?;
                if automatic { self.auth().target_version(order)?; }
                let patch=call("workflow.reserve",&[job.clone(),runtime.clone(),failures.clone(),json!(details.get("interrupted").is_some())])?;
                self.ledger.save(job,patch,"RESERVE",num(&current["now"])?,
                    extend(details,json!({"preflight":preflight,"model":runtime["model"],"cap":runtime["cap"]})))
            })
        };
        let reserved = match reserve() {
            Ok(row) if row.is_null() => return Ok(row),
            Ok(row) => row,
            Err(e) => return self.hold(job, &reason(&e), "R03", details.clone()),
        };
        let execute = || -> Result<Value> {
            let payment = json!({"reservation":reserved["reservation"],"cap":runtime["cap"]});
            ensure!(
                self.services.reserve(&extend(
                    &payment,
                    json!({"model":runtime["model"],"deadline":job["deadline"]})
                ))?,
                "NO_RESERVATION"
            );
            if !self.ledger.current(&reserved)? {
                return Ok(Value::Null);
            }
            let live = self.checked_transaction(|| self.local(order, &reserved))?;
            let candidate = self.candidate.build(
                order,
                &live["plan"],
                num(&reserved["attempt"])?,
                &job["candidate"],
                failures,
                &payment,
            )?;
            self.change(&reserved, || {
                self.ledger.save(
                    &reserved,
                    json!({"phase":"VERIFY","candidate":candidate}),
                    "FREEZE",
                    (self.clock)(),
                    json!({}),
                )
            })
        };
        execute().or_else(|e| self.hold(&reserved, &reason(&e), "R03", details.clone()))
    }

    fn receipt(&self, order: &Value, plan: &Value, candidate: &Value, saved: &Value) -> Result<()> {
        let receipt = self
            .review
            .read_receipt(order, plan, candidate)
            .map_err(|error| {
                // An unavailable verifier store must not roll back a stop in the factory's own ledger.
                if error.is::<rusqlite::Error>() {
                    anyhow::anyhow!("MISSING_RECEIPT")
                } else {
                    error
                }
            })?;
        ensure!(receipt == saved["receipt"], "RECEIPT");
        Ok(())
    }

    pub fn verify(&self, job: &Value) -> Result<Value> {
        self.outside()?;
        let order = &job["order"];
        let candidate = &job["candidate"];
        let mut reference = Value::Null;
        let mut inspect = || -> Result<Value> {
            let live = self.checked_transaction(|| self.local(order, job))?;
            let plan = &live["plan"];
            let trial = call("binding", &[plan.clone(), candidate.clone()])?;
            let key = trial.as_str().context("BINDING")?;
            reference = self.ledger.get("verification", key)?;
            if reference.is_null() {
                let observed = self.review.verify(order, plan, candidate)?;
                ensure!(observed["proof"]["binding"] == trial, "BINDING");
                reference = self.change(job, || {
                    let prior = self.ledger.get("verification", key)?;
                    if prior.is_null() {
                        store_evidence(&self.ledger, &observed)
                    } else {
                        Ok(prior)
                    }
                })?;
                if reference.is_null() {
                    return Ok(Value::Null);
                }
            }
            let saved = observation(&self.ledger, &self.keys, plan, candidate, &reference)?;
            if saved["failures"] != json!([]) {
                let failures = call(
                    "evidence.repairable",
                    &[
                        plan.clone(),
                        candidate.clone(),
                        self.config["profile"].clone(),
                        saved["proof"].clone(),
                        saved["artifacts"].clone(),
                        saved["failures"].clone(),
                    ],
                )?;
                self.receipt(order, plan, candidate, &saved)?;
                return self.build(job, &failures, &json!({"failedProof":reference}));
            }
            self.change(job,||{
                let verified=extend(job,json!({"proofRef":reference}));
                let (context,_)=self.validate(&verified)?;
                let proof=&context["proof"];
                let reports:Vec<_>=proof["reports"].as_array().context("REPORTS")?.iter().map(|r|&r["id"]).collect();
                self.ledger.save(job,json!({"phase":"PUBLISHING","proofRef":reference}),"VERIFIED",(self.clock)(),
                    json!({"reports":reports,"positiveControl":proof["positiveControl"],"mutations":proof["mutations"]}))
            })
        };
        inspect().or_else(|e| {
            self.hold(
                job,
                &reason(&e),
                "R04_R13",
                json!({"failedProof":reference}),
            )
        })
    }

    fn validate(&self, job: &Value) -> Result<(Value, Value)> {
        let order = &job["order"];
        let candidate = &job["candidate"];
        let actual = self.candidate.inspect(
            order,
            candidate["head"].as_str().context("BINDING")?,
            num(&job["attempt"])?,
        )?;
        check(call("checkParent", &[order.clone(), actual.clone()])?)?;
        ensure!(&actual == candidate, "BINDING");
        let live = self.local(order, job)?;
        let plan = &live["plan"];
        let saved = observation(&self.ledger, &self.keys, plan, candidate, &job["proofRef"])?;
        let proof = checked_proof(plan, candidate, &self.config["profile"], &saved)?;
        self.receipt(order, plan, candidate, &saved)?;
        let receipt = &saved["receipt"]["data"]["receiptDigest"];
        let mut ctx = json!({"order":order,"plan":plan,"candidate":candidate,"proof":proof,"receiptDigest":receipt,"statusSha":job["statusSha"]});
        if !job["pr"].is_null() {
            ctx["candidate"]["pr"] = job["pr"].clone()
        }
        check(call(
            "checkEvidence",
            &[
                ctx.clone(),
                json!({"inputs":live["inputs"],"epoch":plan["epoch"],"receiptDigest":receipt}),
            ],
        )?)?;
        Ok((ctx, live))
    }

    pub fn prepare(&self, job: &Value) -> Result<Option<Prepared>> {
        self.outside()?;
        if !job["pending"].is_null()
            || !matches!(job["phase"].as_str(), Some("PUBLISHING" | "PUBLISHED"))
        {
            return Ok(None);
        }
        let writes = call("workflow.writes", &[])?;
        let kind = writes[job["done"].as_array().context("STATE")?.len()]
            .as_str()
            .context("STATE")?;
        let prepare = || -> Result<Option<Prepared>> {
            let context = self.change(job, || {
                let (mut context, live) = self.validate(job)?;
                let wait = &job["ciWait"];
                if !wait.is_null() {
                    let now = num(&live["now"])?;
                    ensure!(now < num(&wait["deadline"])?, "DEADLINE");
                    if now < num(&wait["nextPoll"])? {
                        return Ok(Value::Null);
                    }
                }
                context["ciWait"] = wait.clone();
                context["approvalSource"] = job["approvalSource"].clone();
                Ok(context)
            })?;
            if context.is_null() {
                return Ok(None);
            }
            let remote = self.github.prepare(kind, &context)?;
            if !remote["wait"].is_null() {
                self.change(job, || {
                    let live = self.local(&job["order"], job)?;
                    let now = num(&live["now"])?;
                    self.protection(now, num(&remote["expiresAt"])?)?;
                    let deadline = num(&live["expiresAt"])?;
                    let wait = extend(
                        &remote["wait"],
                        json!({"kind":kind,"nextPoll":now.saturating_add(5).min(deadline),"deadline":deadline}),
                    );
                    self.ledger
                        .save(job, json!({"ciWait":wait}), "CI_WAIT", now, wait)
                })?;
                return Ok(None);
            }
            let key = format!("{}/{kind}", id(job)?);
            let current = self.change(job, || {
                self.ledger.append(
                    "read",
                    &key,
                    &json!({"at":(self.clock)(),"version":job["version"],
                    "owner":job["owner"],"request":digest(&remote["request"])}),
                )?;
                Ok(json!(true))
            })?;
            Ok((current == true).then(|| Prepared {
                job: job.clone(),
                kind: kind.into(),
                remote,
            }))
        };
        prepare().or_else(|e| {
            self.hold(job, &reason(&e), "R06_R14", json!({}))?;
            Ok(None)
        })
    }

    fn protection(&self, now: u64, until: u64) -> Result<()> {
        if self.config["mode"] != "local" {
            let http_now = timestamp();
            ensure!(http_now > 0 && now.max(http_now) < until, "PROTECTION");
        }
        Ok(())
    }

    fn authorize_write(&self, job: &Value, kind: &str, remote: &Value, key: &str) -> Result<Value> {
        let (context, live) = self.validate(job)?;
        let order = &context["order"];
        let plan = &context["plan"];
        let request = &remote["request"];
        let spent = !self.ledger.get("operation", key)?.is_null();
        let unspent = call(
            "workflow.issue",
            &[
                job.clone(),
                json!(kind),
                request.clone(),
                remote["live"].clone(),
                json!(spent),
            ],
        )?;
        ensure!(live["authorized"] == true, "SHADOW");
        let until = num(&remote["expiresAt"])?;
        self.protection(num(&live["now"])?, until)?;
        if self.config["mode"] != "local" {
            ensure!(
                self.services
                    .continuity(job["auditRef"].as_str().context("AUDIT")?, key)?,
                "LEDGER"
            );
        }
        if kind == "merge" {
            let snapshot = json!({"order":order,"plan":plan,"candidate":context["candidate"],"proof":context["proof"],
                "live":extend(&remote["live"],json!({"inputs":live["inputs"],"epoch":plan["epoch"],"health":live["health"],
                "policyDigest":call("policyDigest",std::slice::from_ref(plan))?,"receiptDigest":context["receiptDigest"],
                "authorized":live["authorized"],"withinBudget":num(&live["now"])?<num(&job["deadline"])?
                    && num(&job["cost"])?<=num(&self.config["runtime"]["budget"])?,"unspent":unspent}))});
            let decision = call("gate", &[snapshot])?;
            ensure!(
                decision == "ALLOW_INTENT",
                "{}",
                decision.as_str().unwrap_or("GUARD")
            );
        }
        let history = self.ledger.history("read", key)?;
        let readers = history
            .as_array()
            .context("LEDGER")?
            .iter()
            .filter(|r| r["version"] == job["version"])
            .count();
        ensure!(readers > 0, "LEDGER");
        let current = self.local(order, job)?;
        self.protection(num(&current["now"])?, until)?;
        Ok(
            json!({"kind":kind,"readers":readers,"valid":true,"health":current["healthRef"],"receiptDigest":context["receiptDigest"],
            "configDigest":current["health"]["configDigest"],"request":digest(request),"body":digest(&request["body"]),"at":current["now"]}),
        )
    }

    pub fn consume(&self, prepared: Prepared) -> Result<Value> {
        self.outside()?;
        let Prepared { job, kind, remote } = prepared;
        let key = format!("{}/{kind}", id(&job)?);
        self.change(&job,||{
            let evidence=match self.authorize_write(&job,&kind,&remote,&key){
                Ok(e)=>e,
                Err(e) if e.is::<rusqlite::Error>()=>return Err(e),
                Err(e)=>return self.hold(&job,&reason(&e),"R07_R08",json!({})),
            };
            let at=num(&evidence["at"])?;
            self.ledger.put("operation",&key,&json!({"request":remote["request"],"owner":job["owner"],"version":job["version"],"at":at}))?;
            let phase=if kind=="merge"{"ISSUED"}else{"PUBLISHING"};
            self.ledger.save(&job,json!({"phase":phase,"pending":kind,"issuedAt":at,"polls":0,"ciWait":null}),"ISSUE",at,evidence)
        })
    }

    fn can_dispatch(&self, issued: &Value, until: u64) -> bool {
        let valid = || -> Result<()> {
            self.validate(issued)?;
            let live = self.local(&issued["order"], issued)?;
            self.protection(num(&live["now"])?, until)
        };
        self.ledger.db.is_autocommit() && self.change(issued,||{
            if let Err(e)=valid(){
                let why=reason(&e);
                self.auth().revoke(&issued["order"],&why)?;
                self.ledger.append("notice",id(issued)?,&json!({"at":(self.clock)(),"operation":operation(issued)?,"action":"READ_ONLY","reason":why}))?;
                return Ok(json!(false))
            }
            Ok(json!(true))
        }).is_ok_and(|ok|ok==true)
    }

    pub fn publish(&self, job: &Value) -> Result<Value> {
        let Some(prepared) = self.prepare(job)? else {
            return Ok(Value::Null);
        };
        let issued = self.consume(prepared)?;
        if issued["pending"].is_null() {
            return Ok(issued);
        }
        let key = operation(&issued)?;
        let op = self.ledger.get("operation", &key)?;
        self.outside()?;
        if !self.ledger.current(&issued)? || !self.ledger.get("revoked", id(&issued)?)?.is_null() {
            return Ok(issued);
        }
        let Ok(response) = self
            .github
            .send(&op["request"], &|expiry| self.can_dispatch(&issued, expiry))
        else {
            return Ok(issued);
        };
        self.change(&issued, || {
            self.ledger.put("response", &key, &response)?;
            self.ledger.save(
                &issued,
                json!({}),
                "RESPONSE",
                (self.clock)(),
                json!({"kind":issued["pending"],"response":response}),
            )
        })
    }

    pub fn observe(&self, job: &Value, manual: bool) -> Result<Value> {
        self.outside()?;
        if job["pending"].is_null() || !self.ledger.current(job)? {
            return Ok(Value::Null);
        }
        let kind = job["pending"].as_str().context("STATE")?;
        let key = operation(job)?;
        let op = self.ledger.get("operation", &key)?;
        let request = &op["request"];
        ensure!(request["kind"] == kind, "LEDGER");
        let response = self.ledger.get("response", &key)?;
        let now = (self.clock)();
        let polls = num(&job["polls"])?;
        if !manual
            && polls > 0
            && (polls >= num(&call("workflow.polls", &[])?)?
                || now == 0
                || job["nextPoll"].as_u64().is_none_or(|next| next > now))
        {
            return Ok(Value::Null);
        }
        let observed = self
            .github
            .observe(request, &response)
            .unwrap_or_else(|_| json!({"state":"UNKNOWN"}));
        self.change(job,||{
            let at=(self.clock)();
            let evidence=extend(&observed,json!({"kind":kind,"manual":manual,"revoked":self.ledger.get("revoked",id(job)?)?}));
            let finished=json!({"pending":null,"nextPoll":null,"lastQuery":at});
            match observed["state"].as_str(){
                Some("INCIDENT")=>{
                    self.auth().stop("SUSPENDED","INCIDENT",&json!(key))?;
                    return self.ledger.save(job,extend(&finished,json!({"phase":"INCIDENT","reason":observed["reason"]})),"INCIDENT",at,
                        extend(&evidence,json!({"rule":"R10","recovery":self.config["owner"],"stopped":self.auth().scope(),
                            "impact":{"head":request["head"],"pr":request["pr"]}})))
                }
                Some("REJECTED")=>{
                    self.auth().revoke(&job["order"],observed["reason"].as_str().unwrap_or("REJECTED"))?;
                    return self.ledger.save(job,extend(&finished,json!({"phase":"HELD","reason":observed["reason"]})),"OBSERVE",at,
                        extend(&evidence,json!({"rule":"R07","decision":"REVIEW_AND_REAPPROVE"})))
                }
                Some("APPLIED")=>{},
                _=>{
                    let state=call("workflow.unknown",&[job.clone(),json!(at),observed["retryAfter"].clone(),json!(manual)])?;
                    if state["nextPoll"].is_null(){
                        self.ledger.append("notice",id(job)?,&json!({"at":at,"operation":key,"action":"READ_ONLY","request":request}))?;
                    }
                    return self.ledger.save(job,state,"TIMEOUT",at,extend(&evidence,json!({"operation":key,"action":"READ_ONLY"})))
                }
            }
            let mut done=job["done"].as_array().context("STATE")?.clone();
            done.push(json!(kind));
            let mut outcome=extend(&finished,json!({"done":done,"phase":"PUBLISHING"}));
            match kind{
                "createRef"=>{},
                "createPR"=>{
                    ensure!(num(&observed["pr"])? >0,"PR");
                    outcome["pr"]=observed["pr"].clone();
                }
                "publishStatus"=>{
                    outcome["statusSha"]=request["sha"].clone();
                    if job["phase"]=="UNKNOWN"{
                        let confirmed=self.ledger.save(job,outcome,"OBSERVE",at,evidence)?;
                        return self.ledger.save(&confirmed,json!({"phase":"PUBLISHED"}),"PUBLISHED",at,json!({}))
                    }
                    outcome["phase"]=json!("PUBLISHED");
                }
                "merge"=>{
                    let merge=crate::github::oid(&observed["merge"])?;
                    outcome=extend(&outcome,json!({"phase":"MERGED","merge":merge,"confirmedAt":at}));
                    self.auth().gov().track(&job["order"],&json!({"merge":merge,"confirmedAt":at,
                        "changeClass":job["changeClass"],"allow":job["allow"]}))?;
                }
                _=>bail!("STATE")
            }
            self.ledger.save(job,outcome,"OBSERVE",at,evidence)
        })
    }

    pub fn drive(&self, start: &Value) -> Result<Value> {
        let mut job = start.clone();
        while self.ledger.current(&job)? {
            let step = call("workflow.step", std::slice::from_ref(&job))?;
            let next = match step.as_str() {
                Some("OBSERVE") => self.observe(&job, false)?,
                Some("BUILD") => self.build(&job, &json!([]), &json!({}))?,
                Some("VERIFY") => self.verify(&job)?,
                Some("PUBLISH") => self.publish(&job)?,
                Some("WAIT" | "STOP") => return Ok(result(&job)),
                _ => bail!("STATE"),
            };
            if next.is_null() {
                break;
            }
            job = next;
        }
        Ok(result(&self.ledger.load(id(start)?)?))
    }

    pub fn reconcile(&self, key: &str, mut sleep: impl FnMut(u64)) -> Result<Value> {
        let limit = num(&call("workflow.polls", &[])?)?;
        loop {
            let job = self.ledger.load(key)?;
            ensure!(!job.is_null(), "STATE");
            if job["pending"].is_null() || num(&job["polls"])? >= limit {
                break;
            }
            let now = (self.clock)();
            if job["polls"] != 0 && (now == 0 || job["nextPoll"].is_null()) {
                break;
            }
            if let Some(next) = job["nextPoll"].as_u64().filter(|t| *t > now) {
                sleep(next - now);
                if !self.ledger.current(&job)? || (self.clock)() < next {
                    break;
                }
            }
            let state = self.observe(&job, false)?;
            if state.is_null() {
                break;
            }
            if state["pending"].is_null() && !terminal(&state) {
                self.drive(&state)?;
            }
        }
        Ok(result(&self.ledger.load(key)?))
    }

    pub fn resume(
        &self,
        key: &str,
        version: u64,
        owner: u64,
        stopped: impl FnOnce(&Value) -> bool,
    ) -> Result<Value> {
        self.outside()?;
        let job = self.ledger.load(key)?;
        ensure!(
            job["version"] == version && job["owner"] == owner,
            "STALE_WORKER"
        );
        if terminal(&job) {
            return Ok(result(&job));
        }
        ensure!(stopped(&job), "STOP_UNKNOWN");
        let acquired = self.change(&job, || {
            self.ledger.save(
                &job,
                json!({"owner":owner+1}),
                "TAKEOVER",
                (self.clock)(),
                json!({}),
            )
        })?;
        if acquired.is_null() {
            return Ok(result(&self.ledger.load(key)?));
        }
        if acquired["phase"] != "BUILD" {
            return self.drive(&acquired);
        }
        let saved = self.candidate.recover(
            &acquired["order"],
            acquired["orderDigest"].as_str().context("STATE")?,
            num(&acquired["attempt"])?,
        );
        let next = match saved {
            Err(e) => self.hold(&acquired, &reason(&e), "R03", json!({}))?,
            Ok(v) if v.is_null() => self.build(
                &acquired,
                &acquired["failures"],
                &json!({"interrupted":acquired["attempt"]}),
            )?,
            Ok(v) => self.change(&acquired, || {
                self.ledger.save(
                    &acquired,
                    json!({"phase":"VERIFY","candidate":v}),
                    "FREEZE",
                    (self.clock)(),
                    json!({}),
                )
            })?,
        };
        if next.is_null() {
            return Ok(result(&self.ledger.load(key)?));
        }
        self.drive(&next)
    }

    pub fn retire(&self, key: &str, stopped: impl FnOnce(&Value) -> bool) -> Result<()> {
        let job = self.ledger.load(key)?;
        ensure!(
            job["phase"] == "HELD"
                && !job["pr"].is_null()
                && job["pending"].is_null()
                && stopped(&job),
            "PREVIOUS_WORK"
        );
        let op = self.ledger.get("operation", &format!("{key}/createPR"))?;
        ensure!(
            self.github.closed(&op["request"], num(&job["pr"])?)?,
            "PR_OPEN"
        );
        self.ledger.atomic(|| {
            self.ledger
                .put("closed", key, &json!({"pr":job["pr"],"at":(self.clock)()}))
        })
    }

    pub fn follow_up(&self, key: &str, observation: &Value) -> Result<Value> {
        let job = self.ledger.load(key)?;
        ensure!(job["phase"] == "MERGED", "NOT_MERGED");
        self.auth().gov().observe(
            &job["order"],
            &extend(observation, json!({"merge":job["merge"]})),
            (self.clock)(),
        )
    }

    pub fn supervise(
        &self,
        key: &str,
        sample: &Value,
        stop_worker: impl FnOnce(&Value) -> Result<()>,
    ) -> Result<Value> {
        let job = self.ledger.load(key)?;
        if job.is_null() || terminal(&job) {
            return Ok(Value::Null);
        }
        let start = num(&job["started"])?;
        let mut seen = HashSet::new();
        let mut outstanding = usize::MAX;
        let mut events = vec![];
        let trace = self.ledger.trace(key)?;
        for row in trace.as_array().context("AUDIT")? {
            let unresolved: HashSet<_> = row["failures"]
                .as_array()
                .context("AUDIT")?
                .iter()
                .filter_map(|v| {
                    let (suite, _) = v.as_str()?.split_once('/')?;
                    suite
                        .strip_prefix("public-")
                        .or_else(|| suite.strip_prefix("private-"))
                })
                .collect();
            let fewer = !unresolved.is_empty()
                && outstanding != usize::MAX
                && unresolved.len() < outstanding;
            if !unresolved.is_empty() {
                outstanding = outstanding.min(unresolved.len())
            }
            events.push(json!({"at":num(&row["at"])?.saturating_sub(start),"firstStage":seen.insert(row["phase"].as_str()),
                "fewerUnresolved":fewer,"newCheck":row["event"]=="VERIFIED"}));
        }
        let pending = !job["pending"].is_null();
        let profile = &self.config["profile"];
        let limits = if job["phase"] == "BUILD" && !profile["agentLimits"].is_null() {
            &profile["agentLimits"]
        } else {
            &profile["limits"]
        };
        let decision = call(
            "monitor",
            &[
                json!(events),
                extend(
                    sample,
                    json!({"now":(self.clock)().saturating_sub(start),"pending":pending}),
                ),
                limits.clone(),
            ],
        )?;
        if decision == "CONTINUE" {
            return Ok(decision);
        }
        let stopped = self.change(&job, || {
            self.auth().revoke(&job["order"], "RESOURCE")?;
            if !pending {
                return self.hold(&job, "RESOURCE", "R19", json!({"sample":sample}));
            }
            self.ledger.append(
                "notice",
                key,
                &json!({"action":decision,"at":(self.clock)(),"sample":sample}),
            )?;
            Ok(job.clone())
        })?;
        if !stopped.is_null() && !pending {
            stop_worker(&job)?
        }
        Ok(decision)
    }
}

pub struct Client<'a>(pub(crate) &'a Factory);
impl Client<'_> {
    pub(crate) fn access(&self, principal: &str, key: &str) -> Result<()> {
        ensure!(self.0.services.authorize(principal, key)?, "ACCESS");
        Ok(())
    }
    pub fn submit(&self, principal: &str, raw: &str) -> Result<Value> {
        let Some(order) = order::parse(raw) else {
            return Ok(json!("INVALID_ORDER"));
        };
        let key = key_of(&order);
        self.access(principal, &key)?;
        let admitted = self.0.admit(raw)?;
        if admitted["job"].is_null() {
            return Ok(admitted["result"].clone());
        }
        let response = self.0.drive(&admitted["job"])?;
        if response["phase"] != "UNKNOWN" {
            return Ok(response);
        }
        self.0.reconcile(&key, |seconds| {
            std::thread::sleep(std::time::Duration::from_secs(seconds))
        })
    }
    pub fn audit(&self, principal: &str, key: &str, reference: &str) -> Result<Value> {
        self.access(principal, key)?;
        let row = self.0.ledger.audit(reference)?;
        ensure!(row["id"] == key, "ACCESS");
        Ok(row)
    }
    pub fn evidence(
        &self,
        principal: &str,
        key: &str,
        reference: &str,
        suite: &str,
    ) -> Result<Value> {
        self.access(principal, key)?;
        let job = self.0.ledger.load(key)?;
        ensure!(!job["proofRef"].is_null(), "EVIDENCE");
        let approval = self.0.auth().approval(&job["order"])?;
        let plan = &approval["plan"];
        let config = self.0.ledger.get(
            "profile",
            plan["profileDigest"].as_str().context("EVIDENCE")?,
        )?;
        ensure!(digest(&config) == plan["profileDigest"], "EVIDENCE");
        let saved = observation(
            &self.0.ledger,
            &self.0.keys,
            plan,
            &job["candidate"],
            &job["proofRef"],
        )?;
        let proof = checked_proof(plan, &job["candidate"], &config["profile"], &saved)?;
        let report = proof["reports"]
            .as_array()
            .context("EVIDENCE")?
            .iter()
            .find(|r| r["id"] == suite)
            .context("EVIDENCE")?;
        ensure!(
            report["artifact"] == reference
                || saved["receipt"]["data"]["receiptDigest"] == reference,
            "EVIDENCE"
        );
        Ok(json!({"report":report,"receipt":saved["receipt"]}))
    }
}
