use crate::{
    authority::Authority,
    candidate::Candidate,
    candidate_git::init_fixture,
    digest,
    factory::{Factory, Services},
    github_local::Local,
    governance::seed_proposal,
    integrity::*,
    key_of,
    ledger::Ledger,
    verifier::{ReviewAuthority, Verifier},
};
use anyhow::{Context, Result, ensure};
use ring::signature::Ed25519KeyPair;
use serde_json::{Value, json};
use std::{cell::Cell, path::Path, rc::Rc};

pub(crate) struct Simulation {
    pub(crate) now: Cell<u64>,
    pub(crate) maintainer: Ed25519KeyPair,
    pub(crate) monitor: Ed25519KeyPair,
    pub(crate) verifier: Ed25519KeyPair,
    pub(crate) config: Value,
    pub(crate) keys: Value,
    pub(crate) order: Value,
    pub(crate) answers: Vec<Value>,
    pub(crate) dir: tempfile::TempDir,
}

impl Services for Simulation {
    fn now(&self) -> u64 {
        self.now.get()
    }
    fn authorize(&self, principal: &str, key: &str) -> Result<bool> {
        Ok(principal == "demo" && key == key_of(&self.order))
    }
    fn reserve(&self, _: &Value) -> Result<bool> {
        Ok(true)
    }
    fn continuity(&self, _: &str, _: &str) -> Result<bool> {
        Ok(false)
    }
}
pub(crate) struct LocalReview(pub(crate) Rc<Simulation>);
impl ReviewAuthority for LocalReview {
    fn now(&self) -> u64 {
        self.0.now()
    }
    fn sign(&self, data: &Value) -> Result<Value> {
        Ok(seal(&self.0.verifier, data))
    }
    fn lookup(&self, id: &str) -> Result<Value> {
        let s = &self.0;
        let ledger = Ledger::read_only(s.vault())?;
        ensure!(ledger.get("revoked", id)?.is_null(), "REVOKED");
        let auth = Authority {
            ledger: &ledger,
            keys: &s.keys,
            config: &s.config,
            clock: &|| self.now(),
        };
        let approval = ledger.get("approval", id)?;
        let material = auth.gov().material(&approval["data"]["order"])?;
        Ok(json!({"approval":approval,"material":material}))
    }
}

impl Simulation {
    pub(crate) fn load(multi: bool) -> Result<Self> {
        let example: Value = serde_json::from_str(if multi {
            include_str!("../examples/pager/multi.json")
        } else {
            include_str!("../examples/pager/single.json")
        })?;
        let dir = tempfile::tempdir()?;
        let mut order = example["order"].clone();
        order["base"] = init_fixture(&dir.path().join("repo"), &example["base"])?.into();
        let mut config = example["config"].clone();
        config["runtime"]["vault"] = json!(dir.path().join("factory.sqlite"));
        let answers = example["answers"].as_array().context("FIXTURE")?.clone();
        let (maintainer, monitor, verifier) = (generate_key()?, generate_key()?, generate_key()?);
        let keys = json!({"maintainer":public_key(&maintainer),"monitor":public_key(&monitor),"verifier":public_key(&verifier)});
        Ok(Self {
            now: Cell::new(timestamp()),
            maintainer,
            monitor,
            verifier,
            config,
            keys,
            order,
            answers,
            dir,
        })
    }
    pub(crate) fn vault(&self) -> &Path {
        Path::new(
            self.config["runtime"]["vault"]
                .as_str()
                .expect("local vault"),
        )
    }

    fn connect(self: &Rc<Self>) -> Result<Factory> {
        let dir = self.dir.path().join("repo");
        let candidate = if self.config["runtime"]["runnerImage"].is_null() {
            Candidate::fixture(&dir, &self.config, self.answers.clone())?
        } else {
            Candidate::new(&dir, &self.config)?
        };
        let github = Local::new(&dir, &self.config, self.vault())?;
        let review = Verifier::new(
            &dir,
            &self.dir.path().join("review.sqlite"),
            &self.config,
            &self.keys,
            Box::new(LocalReview(self.clone())),
        )?;
        Factory::connect(
            self.config.clone(),
            self.keys.clone(),
            candidate,
            Box::new(github),
            Box::new(review),
            self.clone(),
        )
    }
    fn start(self: &Rc<Self>) -> Result<Factory> {
        let f = self.connect()?;
        self.approve(&f)?;
        Ok(f)
    }

    pub(crate) fn qualify(&self, f: &Factory) -> Result<()> {
        let auth = f.auth();
        let now = self.now();
        let generation = auth.begin()?;
        let mut cert=auth.certificate(&json!({"generation":generation,"changeClass":"navigation","issuedAt":now,
            "expiresAt":now+3600,"maxGap":120,"schedule":[{"id":"scheduled","start":now+300,"deadline":now+600}]}))?;
        cert["report"] = json!({"evidence":digest(&json!(["simulation",generation]))});
        #[cfg(test)]
        if self.config["mode"] == "qualification" {
            cert["report"]["dedicatedRepo"] = self.order["repo"].clone();
            cert["report"]["testOnly"] = json!(true);
        }
        let heartbeat = json!({"type":"monitor","scope":auth.scope(),"generation":generation,
            "configDigest":cert["qualification"]["configDigest"],"at":now,"evidence":digest(&json!(["heartbeat",now]))});
        auth.grant(
            &seal(&self.maintainer, &cert),
            &seal(&self.monitor, &heartbeat),
        )?;
        Ok(())
    }

    pub(crate) fn approve(&self, f: &Factory) -> Result<()> {
        self.qualify(f)?;
        let now = self.now();
        let auth = f.auth();
        seed_proposal(&auth.gov(), &self.order, now)?;
        auth.approve(&seal(
            &self.maintainer,
            &auth.draft(&self.order, now + 3600, &Value::Null)?,
        ))?;
        Ok(())
    }
}

pub fn run(multi: bool) -> Result<Value> {
    let s = Rc::new(Simulation::load(multi)?);
    let f = s.start()?;
    let key = key_of(&s.order);
    let reply = f.client().submit("demo", &s.order.to_string())?;
    let job = f
        .client()
        .audit("demo", &key, reply["auditRef"].as_str().context("AUDIT")?)?;
    ensure!(
        job["phase"] == "MERGED",
        "{} / {}",
        job["phase"],
        job["reason"]
    );
    let saved = f
        .ledger
        .get("proof", job["proofRef"].as_str().context("PROOF")?)?;
    let proof = &saved["proof"];
    let reports: Vec<_> = proof["reports"]
        .as_array()
        .context("REPORTS")?
        .iter()
        .map(|r| json!([r["id"], r["ran"].as_array().map(Vec::len), r["result"]]))
        .collect();
    let mutations: Vec<_> = proof["mutations"]
        .as_array()
        .context("MUTATIONS")?
        .iter()
        .map(|m| json!([m["id"], m["outcome"]]))
        .collect();
    let trace = f.ledger.trace(&key)?;
    let events: Vec<_> = trace
        .as_array()
        .context("AUDIT")?
        .iter()
        .map(|r| {
            let event = r["event"].as_str().unwrap_or_default();
            if let Some(kind) = r["evidence"]["kind"].as_str() {
                format!("{event}/{kind}")
            } else {
                event.to_owned()
            }
        })
        .collect();
    Ok(
        json!({"phase":job["phase"],"auditRef":reply["auditRef"],"key":key,"attempt":job["attempt"],"events":events,
      "base":s.order["base"],"head":job["candidate"]["head"],"tree":job["candidate"]["tree"],"pr":job["pr"],
      "merge":job["merge"],"reports":reports,"mutations":mutations}),
    )
}

#[cfg(test)]
mod diagnostics;
#[cfg(test)]
mod individual;
#[cfg(test)]
mod outcomes;

#[cfg(test)]
mod validity;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod docker;
