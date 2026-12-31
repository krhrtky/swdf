#[cfg(feature = "typescript")]
use crate::{authority::Authority, governance::time, integrity::authenticate};
use crate::{
    digest,
    governance::{number, positive, text},
    key_of,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
#[cfg(feature = "typescript")]
pub(crate) fn admission(auth: &Authority<'_>, key: &str, delegated: bool) -> Result<()> {
    let slot = auth.ledger.last("slot", &auth.scope())?;
    let assigned = auth.ledger.get("assignment", key)?;
    if delegated {
        ensure!(slot["key"] == key && !assigned.is_null(), "NOT_ASSIGNED");
    } else {
        ensure!(assigned.is_null() && slot["key"].is_null(), "RESERVED");
    }
    Ok(())
}

#[cfg(feature = "typescript")]
fn current(auth: &Authority<'_>, expected: &Value, now: u64) -> Result<Value> {
    let ledger = auth.ledger;
    let scope = auth.scope();
    let envelope = ledger.last("delegation", &scope)?;
    let permit = authenticate(auth.keys, "maintainer", "delegation", &envelope)?;
    let id = digest(&permit);
    let schedule = ledger.last("wake", &scope)?;
    let started = ledger.last("started", &scope)?;
    ensure!(
        expected == &id
            && permit["scope"] == scope
            && time(now)
            && permit["mode"] == auth.config["mode"]
            && permit["authorizer"] == auth.keys["authorizer"]
            && permit["sourceKey"] == auth.keys["source"]
            && permit["observer"] == auth.keys["observer"]
            && number(&permit["issuedAt"]) <= now
            && now < number(&permit["expiresAt"])
            && now >= number(&schedule["at"])
            && (started["version"] != permit["version"] || now >= number(&started["at"]))
            && now < number(&schedule["deadline"])
            && ledger.get("cancelled", &id)?.is_null()
            && ledger.last("emergency", "all")? != true,
        "DELEGATION_STOPPED"
    );
    Ok(permit)
}

#[cfg(feature = "typescript")]
pub(crate) fn bind_approval(auth: &Authority<'_>, mut draft: Value) -> Result<Value> {
    let assignment = auth.ledger.get("assignment", &key_of(&draft["order"]))?;
    let decision = &assignment["decision"];
    ensure!(
        decision["order"] == draft["order"] && decision["expiresAt"] == draft["expiresAt"],
        "APPROVAL"
    );
    draft["type"] = "delegatedApproval".into();
    draft["approvalSource"] = "delegation".into();
    for field in ["delegation", "delegationVersion", "selectionRef"] {
        draft[field] = decision[field].clone();
    }
    Ok(draft)
}

#[cfg(feature = "typescript")]
pub(crate) fn verify_approval(auth: &Authority<'_>, entry: &Value, now: u64) -> Result<Value> {
    let data = authenticate(auth.keys, "authorizer", "delegatedApproval", entry)?;
    let key = key_of(&data["order"]);
    admission(auth, &key, true)?;
    let p = current(auth, &data["delegation"], now)?;
    let a = auth.ledger.get("assignment", &key)?;
    let d = &a["decision"];
    let q = &data["plan"]["qualification"];
    let profile = &p["profiles"][a["profile"].as_str().context("PROFILE")?];
    let expiry = number(&data["expiresAt"]);
    ensure!(
        data.get("start").is_none()
            && data["approvalSource"] == "delegation"
            && data["order"] == d["order"]
            && data["delegationVersion"] == p["version"]
            && data["delegation"] == d["delegation"]
            && data["selectionRef"] == d["selectionRef"]
            && digest(&a["selection"]) == d["selectionRef"]
            && data["plan"]["orderDigest"] == digest(&data["order"])
            && profile["config"] == digest(auth.config)
            && profile["qualification"] == *q
            && profile["criteria"] == data["order"]["criteria"]
            && now < expiry
            && expiry <= number(&p["expiresAt"])
            && expiry <= number(&q["expiresAt"])
            && expiry == number(&d["expiresAt"])
            && auth.ledger.get("revoked", &key)?.is_null(),
        "DELEGATED_APPROVAL"
    );
    Ok(data)
}

#[cfg(feature = "typescript")]
pub(crate) fn track(auth: &Authority<'_>, order: &Value, record: &Value) -> Result<()> {
    let key = key_of(order);
    let a = auth.ledger.get("assignment", &key)?;
    if a.is_null() {
        return Ok(());
    }
    let job = auth.ledger.load(&key)?;
    let event = json!({"key":key,"profile":a["profile"],"tracking":record,
        "goal":a["goal"],"tree":job["candidate"]["tree"],"observation":a["observation"]});
    auth.ledger.append("watch", &auth.scope(), &event)
}

#[cfg(feature = "typescript")]
use crate::{call, factory::Factory, governance::array};
#[cfg(feature = "typescript")]
use anyhow::bail;
#[cfg(feature = "typescript")]
use std::{collections::BTreeMap, path::Path, rc::Rc, time::Duration};

mod delegation;
#[cfg(unix)]
mod development;
#[cfg(feature = "typescript")]
mod execute;
#[cfg(feature = "typescript")]
mod intake;
#[cfg(feature = "typescript")]
mod outcome;
#[cfg(feature = "typescript")]
mod permit;
pub(crate) mod product;

#[cfg(not(feature = "typescript"))]
pub struct Worker {
    _private: (),
}

#[cfg(feature = "typescript")]
/// Protected host interfaces. The signing service independently checks the source,
/// policy, selected order and plan before returning either signed decision.
pub trait Environment {
    fn snapshot(&self, permit: &Value) -> Result<Value>;
    fn authorize(&self, permit: &Value, selection: &Value, request: &Value) -> Result<Value>;
    fn observe(&self, watch: &Value, job: &Value) -> Result<Vec<Value>>;
    fn stopped(&self, job: &Value) -> Result<bool>;
}

#[cfg(feature = "typescript")]
pub struct Worker {
    factories: BTreeMap<String, Factory>,
    env: Rc<dyn Environment>,
    local: bool,
}

fn string(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("FORMAT")
}

#[cfg(feature = "typescript")]
impl Worker {
    pub fn new(factories: BTreeMap<String, Factory>, env: Rc<dyn Environment>) -> Result<Self> {
        Self::connect(factories, env, false)
    }

    fn connect(
        factories: BTreeMap<String, Factory>,
        env: Rc<dyn Environment>,
        local: bool,
    ) -> Result<Self> {
        let first = factories.values().next().context("PROFILES")?;
        ensure!(
            (local && first.config["mode"] == "local")
                || (!local
                    && matches!(
                        first.config["mode"].as_str(),
                        Some("qualification" | "auto")
                    )),
            "MODE"
        );
        for (id, f) in &factories {
            ensure!(
                !id.is_empty()
                    && f.config["delegationProfile"] == *id
                    && f.config["mode"] == first.config["mode"]
                    && f.auth().scope() == first.auth().scope()
                    && f.keys == first.keys
                    && f.config["runtime"]["vault"] == first.config["runtime"]["vault"],
                "PROFILE_SCOPE"
            );
        }
        Ok(Self {
            factories,
            env,
            local,
        })
    }

    fn primary(&self) -> &Factory {
        self.factories.values().next().expect("nonempty profiles")
    }

    pub fn factory(&self, name: &str) -> Result<&Factory> {
        self.factories.get(name).context("PROFILE")
    }

    fn permit(&self) -> Result<Value> {
        let f = self.primary();
        authenticate(
            &f.keys,
            "maintainer",
            "delegation",
            &f.ledger.last("delegation", &f.auth().scope())?,
        )
    }

    fn cycle(&self, p: &Value, allow_selection: bool) -> Result<Value> {
        let f = self.primary();
        let scope = f.auth().scope();
        let slot = f.ledger.last("slot", &scope)?;
        let enabled = self.check_schedule().is_ok();
        if let Some(key) = slot["key"].as_str() {
            let job = f.ledger.load(key)?;
            if !job["pending"].is_null() {
                let step = self.progress(p, key)?;
                self.observe()?;
                return Ok(step);
            }
        }
        self.observe()?;
        let slot = f.ledger.last("slot", &scope)?;
        if !enabled || self.check_schedule().is_err() {
            if let Some(key) = slot["key"].as_str() {
                let job = f.ledger.load(key)?;
                if job["phase"] != "MERGED" {
                    self.progress(p, key)?;
                }
            }
            return Ok(json!({"result":"HELD","reason":"INACTIVE"}));
        }
        for (id, profile) in &self.factories {
            let live = profile.auth().health()?;
            if live.is_null() || live["q"] != p["profiles"][id]["qualification"] {
                self.cancel("QUALIFICATION")?;
                bail!("QUALIFICATION")
            }
        }
        if let Some(key) = slot["key"].as_str() {
            return self.progress(p, key);
        }
        if !allow_selection {
            return Ok(json!({"result":"WAIT","reason":"INDIVIDUAL_CHECK"}));
        }
        self.select(p)
    }

    pub fn tick(&self) -> Result<Value> {
        self.tick_scoped(true, None)
    }

    pub fn tick_with_individual(
        &self,
        individual: &Factory,
        interval: u64,
        expires_at: u64,
        stopped: impl Fn(&Value) -> bool,
    ) -> Result<Value> {
        let f = self.primary();
        let scope = f.auth().scope();
        ensure!(
            individual.auth().scope() == scope
                && individual.config["mode"] == f.config["mode"]
                && individual.config["runtime"]["vault"] == f.config["runtime"]["vault"]
                && individual.keys == f.keys,
            "PROFILE_SCOPE"
        );
        let poll = || individual.poll_individual(interval, expires_at, stopped);
        let (individual, delegated) = if f.ledger.last("slot", &scope)?["key"].is_null() {
            let individual = poll();
            let delegated = self.tick_scoped(individual.is_ok(), None);
            (individual?, delegated?)
        } else {
            let delegated = self.tick();
            let individual = poll();
            (individual?, delegated?)
        };
        let next = [individual["next"].as_u64(), delegated["next"].as_u64()]
            .into_iter()
            .flatten()
            .min()
            .context("TIME")?;
        Ok(json!({"individual":individual,"delegation":delegated,"next":next}))
    }

    fn tick_scoped(&self, allow_selection: bool, expected: Option<&str>) -> Result<Value> {
        let f = self.primary();
        // A separate database holds the process lock so network calls never block a revocation.
        let vault = Path::new(string(&f.config["runtime"]["vault"])?);
        let mut path = vault.as_os_str().to_owned();
        path.push(".worker");
        let lock = rusqlite::Connection::open(Path::new(&path))?;
        lock.busy_timeout(Duration::ZERO)?;
        if let Err(e) = lock.execute_batch("BEGIN IMMEDIATE") {
            if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) {
                return Ok(json!({"result":"WAIT"}));
            }
            return Err(e.into());
        }
        let p = self.permit()?;
        if let Some(id) = expected {
            ensure!(digest(&p) == id, "STALE_DELEGATION");
        }
        let scope = f.auth().scope();
        let start = f.services.now();
        let scheduled = f.ledger.atomic(|| {
            if current(&f.auth(), &json!(digest(&p)), start).is_err() {
                self.disarm(&p, "SCHEDULE")?;
            }
            let scheduled = number(&f.ledger.last("wake", &scope)?["next"]);
            f.ledger.append(
                "started",
                &scope,
                &json!({"at":start,"version":p["version"]}),
            )?;
            Ok(scheduled)
        })?;
        let mut result = match self.cycle(&p, allow_selection) {
            Ok(v) => v,
            Err(e) => intake::held(&e),
        };
        let now = f.services.now();
        let mut next = now.checked_add(number(&p["interval"])).context("TIME")?;
        if start < scheduled {
            next = next.min(scheduled);
        }
        let slot = f.ledger.last("slot", &scope)?;
        if let Some(key) = slot["key"].as_str() {
            let job = f.ledger.load(key)?;
            let a = f.ledger.get("assignment", key)?;
            for due in [
                &job["ciWait"]["nextPoll"],
                &job["nextPoll"],
                &job["deadline"],
                &a["decision"]["expiresAt"],
            ] {
                if number(due) > now {
                    next = next.min(number(due));
                }
            }
            if job["phase"] == "MERGED" {
                let deadline = number(&f.auth().gov().get(&a["decision"])?["tracking"]["deadline"]);
                if result["result"] == "MERGED" && next >= deadline {
                    next = now;
                } else if deadline > now {
                    next = next.min((deadline - 1).max(now + 1));
                }
            }
        }
        result["next"] = next.into();
        f.ledger.atomic(|| {
            ensure!(
                f.ledger.last("delegation", &scope)?["data"] == p,
                "STALE_DELEGATION"
            );
            let old = f.ledger.last("wake", &scope)?;
            if now < start || !time(now) || now >= number(&old["deadline"]) {
                self.disarm(&p, "SCHEDULE")?;
            }
            self.schedule(&p, now, next)?;
            f.ledger.append("cycle", &scope, &result)
        })?;
        Ok(result)
    }

    pub fn run(&self, mut keep_running: impl FnMut(&Value) -> bool) -> Result<()> {
        loop {
            let result = self.tick()?;
            if !keep_running(&result) {
                return Ok(());
            }
            let f = self.primary();
            let now = f.services.now();
            let pause =
                if !time(now) || now < number(&f.ledger.last("wake", &f.auth().scope())?["at"]) {
                    self.cancel("SCHEDULE")?;
                    1
                } else {
                    result["next"]
                        .as_u64()
                        .map_or(1, |next| next.saturating_sub(now))
                };
            if pause > 0 {
                std::thread::sleep(Duration::from_secs(pause));
            }
        }
    }
}

#[cfg(feature = "typescript")]
mod local;
#[cfg(feature = "typescript")]
mod search;
#[cfg(feature = "typescript")]
pub use local::run_local;
