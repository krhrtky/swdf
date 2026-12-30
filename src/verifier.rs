use crate::{
    call,
    candidate::Candidate,
    candidate_git::{fetch_candidate, git},
    digest,
    integrity::*,
    key_of,
    ledger::Ledger,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub trait Review {
    fn verify(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value>;
    fn read_receipt(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value>;
}

pub trait ReviewAuthority {
    fn lookup(&self, id: &str) -> Result<Value>;
    fn now(&self) -> u64;
    fn sign(&self, data: &Value) -> Result<Value>;
}

pub struct Verifier {
    #[cfg(test)]
    fixture: Option<Value>,
    repo: PathBuf,
    vault: PathBuf,
    config: Value,
    keys: Value,
    authority: Box<dyn ReviewAuthority>,
}

fn location(path: &Path) -> Result<PathBuf> {
    if path.exists() {
        return Ok(path.canonicalize()?);
    }
    Ok(path
        .parent()
        .context("VERIFIER_CONFIG")?
        .canonicalize()?
        .join(path.file_name().context("VERIFIER_CONFIG")?))
}

impl Verifier {
    #[cfg(test)]
    pub(crate) fn use_fixture(&mut self) {
        let mut config = self.config.clone();
        config["mode"] = json!("local");
        config["runtime"]["runnerImage"] = Value::Null;
        self.fixture = Some(config);
    }
    pub fn new(
        repo: &Path,
        vault: &Path,
        config: &Value,
        keys: &Value,
        authority: Box<dyn ReviewAuthority>,
    ) -> Result<Self> {
        validate_keys(keys)?;
        let main = Path::new(
            config["runtime"]["vault"]
                .as_str()
                .context("VERIFIER_CONFIG")?,
        );
        ensure!(
            repo.is_absolute()
                && main.is_absolute()
                && vault.is_absolute()
                && location(vault)? != location(main)?
                && matches!(
                    config["mode"].as_str(),
                    Some("local" | "qualification" | "auto")
                ),
            "VERIFIER_CONFIG"
        );
        #[cfg(unix)]
        if main.exists() && vault.exists() {
            use std::os::unix::fs::MetadataExt;
            let (a, b) = (main.metadata()?, vault.metadata()?);
            ensure!((a.dev(), a.ino()) != (b.dev(), b.ino()), "VERIFIER_CONFIG");
        }
        Ok(Self {
            #[cfg(test)]
            fixture: None,
            repo: repo.into(),
            vault: vault.into(),
            config: config.clone(),
            keys: keys.clone(),
            authority,
        })
    }

    fn approved(&self, order: &Value, plan: &Value) -> Result<Value> {
        let record = self.authority.lookup(&key_of(order))?;
        let now = self.authority.now();
        let decision = if record["approval"]["data"]["type"] == "delegatedApproval" {
            let ledger = Ledger::read_only(Path::new(
                self.config["runtime"]["vault"].as_str().context("VAULT")?,
            ))?;
            let auth = crate::authority::Authority {
                ledger: &ledger,
                config: &self.config,
                keys: &self.keys,
                clock: &|| now,
            };
            ensure!(
                ledger.get("approval", &key_of(order))? == record["approval"],
                "APPROVAL"
            );
            crate::autonomy::verify_approval(&auth, &record["approval"], now)?
        } else {
            authenticate(&self.keys, "maintainer", "approval", &record["approval"])?
        };
        let q = &plan["qualification"];
        ensure!(
            order == &decision["order"]
                && plan == &decision["plan"]
                && decision["mode"] == self.config["mode"]
                && self.config["owner"] == decision["owner"]
                && plan["profileDigest"] == digest(&self.config)
                && order["repo"] == self.config["repo"]
                && order["target"] == self.config["target"]
                && call("checkPlan", &[order.clone(), plan.clone()])?.is_null(),
            "APPROVAL"
        );
        ensure!(
            now > 0
                && now < decision["expiresAt"].as_u64().context("DEADLINE")?
                && now >= q["issuedAt"].as_u64().context("DEADLINE")?
                && now < q["expiresAt"].as_u64().context("DEADLINE")?,
            "DEADLINE"
        );
        let measured = measure(&self.config, &record["material"])?;
        ensure!(
            measured["inputs"] == plan["inputs"]
                && measured["lists"] == decision["lists"]
                && measured["configDigest"] == q["configDigest"],
            "STALE"
        );
        Ok(json!({"revision":measured["revision"],"at":now}))
    }

    fn reconstruct(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        let dir = tempfile::tempdir()?;
        let attempt = candidate["attempt"].as_u64().context("BUDGET")?;
        let id = plan["orderDigest"].as_str().context("BINDING")?;
        let reference = format!("refs/swdf/candidates/{id}/{attempt}");
        git(
            dir.path(),
            &["init", "--bare", "--object-format=sha1", "--template="],
            None,
        )?;
        fetch_candidate(dir.path(), &self.repo, &reference)?;
        let config = &self.config;
        #[cfg(test)]
        let config = self.fixture.as_ref().unwrap_or(config);
        let reviewer = if config["mode"] == "local" && config["runtime"]["runnerImage"].is_null() {
            Candidate::fixture(dir.path(), config, vec![])?
        } else {
            Candidate::new(dir.path(), &self.config)?
        };
        let frozen = reviewer.recover(order, id, attempt)?;
        ensure!(frozen == *candidate, "BINDING");
        reviewer.verify(order, plan, &frozen)
    }

    fn execute(
        &self,
        order: &Value,
        plan: &Value,
        candidate: &Value,
        read_only: bool,
    ) -> Result<Value> {
        ensure!(
            matches!(candidate["attempt"].as_u64(), Some(1..=3)),
            "BUDGET"
        );
        let start = self.approved(order, plan)?;
        let attempt = digest(&json!([
            plan["orderDigest"],
            plan["policyDigest"],
            candidate["attempt"]
        ]));
        let binding = call("binding", &[plan.clone(), candidate.clone()])?;
        let ledger = if read_only {
            Ledger::read_only(&self.vault).context("MISSING_RECEIPT")?
        } else {
            Ledger::open(&self.vault)?
        };
        let claim = || -> Result<bool> {
            let existing = ledger.get("claim", &attempt)?;
            if existing.is_null() {
                ensure!(!read_only, "MISSING_RECEIPT");
                ledger.put(
                    "claim",
                    &attempt,
                    &json!({"candidate":candidate,"revision":start["revision"],"at":start["at"],
                    "orderDigest":plan["orderDigest"],"policyDigest":plan["policyDigest"]}),
                )?;
                return Ok(true);
            }
            ensure!(
                existing["revision"] == start["revision"]
                    && start["at"].as_u64() >= existing["at"].as_u64()
                    && existing["candidate"] == *candidate,
                "STALE"
            );
            Ok(false)
        };
        let new = if read_only {
            claim()?
        } else {
            ledger.atomic(claim)?
        };
        if new {
            let mut result = self.reconstruct(order, plan, candidate)?;
            let end = self.approved(order, plan)?;
            ensure!(
                start["revision"] == end["revision"] && end["at"].as_u64() >= start["at"].as_u64(),
                "STALE"
            );
            let data = receipt_for(plan, candidate, &result["proof"])?;
            let signed = self.authority.sign(&data)?;
            ensure!(
                authenticate(&self.keys, "verifier", "receipt", &signed)? == data,
                "RECEIPT"
            );
            result["receipt"] = signed;
            store_evidence(&ledger, &result)?;
        }
        let reference = ledger.get("verification", binding.as_str().context("BINDING")?)?;
        let result = observation(&ledger, &self.keys, plan, candidate, &reference)?;
        Ok(if read_only {
            result["receipt"].clone()
        } else {
            result
        })
    }
}
impl Review for Verifier {
    fn verify(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        self.execute(order, plan, candidate, false)
    }
    fn read_receipt(&self, order: &Value, plan: &Value, candidate: &Value) -> Result<Value> {
        self.execute(order, plan, candidate, true)
    }
}
