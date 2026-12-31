use super::super::{checks::api::Api, profile::digest};
use super::*;
use crate::discovery::delegated::Rule;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub mode: String,
    pub repo: u64,
    pub target: String,
    pub source: String,
    pub version: u64,
    pub generation: u64,
    pub interval_seconds: u64,
    pub max_delay_seconds: u64,
    pub timeout_seconds: u64,
    pub max_age_seconds: u64,
    pub ttl_seconds: u64,
    pub observation_seconds: u64,
    pub ci_timeout_seconds: u64,
    pub max_orders: u64,
    pub budget: u64,
    pub profiles: Vec<Entry>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub rule: Rule,
    pub api: Api,
    pub initial: Initial,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Initial {
    samples: u64,
    failures: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub settings: Settings,
    pub issued: u64,
    pub expires: u64,
    pub base: String,
    pub assets: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(in crate::local) struct Simulation {
    pub ci_delay: u64,
    pub changed_sha: bool,
    pub failed_ci: bool,
    pub lose_reply: Option<String>,
    pub missing_observation: bool,
    pub unmet: Option<String>,
    pub bad_first: Option<String>,
    pub late_miss: Option<String>,
    pub failed_qualification: bool,
}

pub(in crate::local) struct Permit {
    pub api: Api,
    pub number: u64,
    pub ci_timeout: u64,
    pub sim: Simulation,
    pub(super) authority: String,
    pub(super) root: PathBuf,
    pub(super) clock: Clock,
    pub(super) deadline: u64,
    pub(super) expires: u64,
    pub(super) selection: String,
}

pub(super) fn check_signature(value: &Value, role: &str) -> Result<()> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ring::signature::{ED25519, UnparsedPublicKey};
    ensure!(
        value.as_object().is_some_and(|v| v.len() == 2) && value["data"].is_object(),
        "INVALID_ENVELOPE"
    );
    let signature = STANDARD.decode(value["signature"].as_str().context("INVALID_SIGNATURE")?)?;
    UnparsedPublicKey::new(&ED25519, profile::mock_key(role).public_key().as_ref())
        .verify(&contract::canonical(&value["data"]), &signature)
        .map_err(|_| anyhow::anyhow!("INVALID_SIGNATURE"))?;
    Ok(())
}

fn verified_id(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}

impl Settings {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.mode == "qualification"
                && self.target == "main"
                && self.repo > 0
                && self.version > 0
                && self.generation > 0
                && verified_id(&self.source),
            "SCOPE"
        );
        ensure!(
            (1..=86400).contains(&self.interval_seconds)
                && (1..=86400).contains(&self.max_delay_seconds)
                && (1..=3600).contains(&self.timeout_seconds)
                && (1..=1800).contains(&self.ci_timeout_seconds)
                && (1..=604800).contains(&self.observation_seconds)
                && (1..=31536000).contains(&self.ttl_seconds)
                && self.max_age_seconds > 0
                && self.budget > 0
                && self.max_orders > 0
                && !self.profiles.is_empty(),
            "LIMITS"
        );
        let mut files = BTreeSet::new();
        let rules = self
            .profiles
            .iter()
            .map(|entry| entry.rule.clone())
            .collect::<Vec<_>>();
        delegated::validate_rules(&rules)?;
        for entry in &self.profiles {
            let r = &entry.rule;
            entry.api.validate()?;
            ensure!(
                verified_id(&r.id)
                    && verified_id(&r.goal)
                    && files.insert(entry.api.file.to_ascii_lowercase())
                    && entry.initial.failures <= entry.initial.samples
                    && entry.initial.samples > 0
                    && [&r.audience, &r.hypothesis, &r.refute]
                        .iter()
                        .all(|s| s.len() <= 1000),
                "PROFILE"
            );
        }
        Ok(())
    }
    pub fn files(&self) -> BTreeMap<String, String> {
        self.profiles
            .iter()
            .map(|e| (e.api.file.clone(), e.api.original()))
            .collect()
    }
    pub fn feed(&self, at: u64) -> Value {
        let mut expected = vec![];
        let mut records = vec![];
        for e in &self.profiles {
            let id = format!("event-{}", e.rule.id);
            expected.push(json!({"id":id,"revision":1}));
            records.push(json!({"id":id,"revision":1,"rule":e.rule.id,"at":at,"publisher":self.source,
                "samples":e.initial.samples,"failures":e.initial.failures,"assigned":false,"resolved":false}));
        }
        json!({"source":self.source,"at":at,"complete":true,"expected":expected,"records":records})
    }
    pub fn entry(&self, id: &str) -> Result<&Entry> {
        self.profiles
            .iter()
            .find(|entry| entry.rule.id == id)
            .context("UNKNOWN_PROFILE")
    }
    pub fn assets(&self) -> Value {
        let profiles: BTreeMap<_, _> = self
            .profiles
            .iter()
            .map(|e| {
                (
                    &e.rule.id,
                    hash(&json!([
                        e.api,
                        e.rule,
                        e.api.criteria(),
                        e.api.original(),
                        e.api.suites(),
                        e.api.mutations(),
                        e.api.input(),
                        instruction(&e.api),
                        self.observation_seconds
                    ])),
                )
            })
            .collect();
        json!({"profiles":profiles,"verifier":digest(include_bytes!("../checks/api.rs")),
            "checks":digest(include_bytes!("../checks.rs")),
            "pager":digest(include_bytes!("../../pager.rs")),
            "discovery":digest(include_bytes!("../../discovery.rs")),
            "ingest":digest(include_bytes!("../../discovery/delegated.rs")),
            "source":digest(include_bytes!("../../discovery/source.rs")),
            "selector":digest(include_bytes!("../../assessment/selection.rs")),
            "observer":digest(include_bytes!("../../assessment/observation.rs")),
            "release":digest(include_bytes!("../release.rs")),"execution":digest(include_bytes!("execution.rs")),
            "git":digest(include_bytes!("../git.rs")),"scheduler":digest(include_bytes!("../autonomy.rs")),
            "ledger":digest(include_bytes!("../ledger.rs")),"driver":digest(include_bytes!("../../local.rs")),
            "policy":digest(include_bytes!("policy.rs")),"store":digest(include_bytes!("store.rs")),
            "profile":digest(include_bytes!("../profile.rs")),"gate":digest(include_bytes!("../../contract.rs")),
            "grammar":digest(include_bytes!("../../pager/expression.rs")),"dependencies":digest(include_bytes!("../../../Cargo.lock")),
            "reservation":BUDGET,"cap":CAP,"investigation":0,"unit":"mock","causeLimit":1,
            "mode":"qualification","authorizer":"authorizer","issuer":"local-maintainer","type":"delegation"})
    }
}
fn instruction(api: &Api) -> String {
    format!(
        "{} の {} の戻り式だけを変更。p, n, 整数1〜21の比較 === !== < <= > >= と真偽値、! && ||、真偽式の括弧のみ。ASCII 1024バイト、ネスト64まで。",
        api.file, api.method
    )
}

impl Permit {
    pub fn instruction(&self) -> String {
        instruction(&self.api)
    }
    pub fn now(&self) -> u64 {
        self.clock.now()
    }
    pub fn guard(&self, now: u64) -> Result<()> {
        let db = Store::open(&self.root)?;
        let time = self.now();
        ensure!(
            time >= now && time < self.expires && time < self.deadline,
            "OUT_OF_TIME"
        );
        db.allowed(&self.authority, time)?;
        let row = db.active()?.context("NO_RESERVATION")?;
        ensure!(
            row.number == self.number && row.selection == self.selection,
            "STALE_SELECTION"
        );
        let signed = db.sealed()?;
        let grant: Grant = serde_json::from_value(signed["data"].clone())?;
        let original = db.scan(Some(row.number))?;
        ensure!(hash(&original) == self.selection, "SELECTION_CHANGED");
        let rules = grant
            .settings
            .profiles
            .iter()
            .map(|e| e.rule.clone())
            .collect::<Vec<_>>();
        let batch = delegated::collect(
            &read_json(&self.root.join("monitor.json"))?,
            &original["source"],
            &grant.settings.source,
            time,
            grant.settings.max_age_seconds,
            &rules,
            &BTreeMap::new(),
        )?;
        ensure!(batch.snapshot == original["source"], "SOURCE_CHANGED");
        let sim = simulation(&self.root)?;
        db.check_signals(&sim, time)?;
        ensure!(
            (!sim.changed_sha || self.sim.changed_sha) && (!sim.failed_ci || self.sim.failed_ci),
            "CI_CHANGED"
        );
        Ok(())
    }
    pub fn health(&self, p: &Profile, now: u64) -> Value {
        let q = &p.plan()["qualification"];
        json!({"repo":p.request["order"]["repo"],"target":"main","generation":q["generation"],"changeClass":q["changeClass"],
            "configDigest":q["configDigest"],"now":now,"trustedClock":true,"monitorAt":now,"state":"HEALTHY",
            "evidenceAuthenticated":true,"runs":[{"id":"check","completedAt":q["issuedAt"],
              "trigger":"SCHEDULED","authenticated":true,"configDigest":q["configDigest"],"generation":q["generation"],"verdict":"PASS"}]})
    }
}

impl Host<'_> {
    pub(super) fn profile(&self, row: &Assignment) -> Result<Profile> {
        let s = &self.grant.settings;
        let entry = s.entry(&row.id)?;
        let api = &entry.api;
        let permit = Permit {
            api: api.clone(),
            number: row.number,
            ci_timeout: s.ci_timeout_seconds,
            sim: simulation(self.dir)?,
            authority: self.authority.clone(),
            root: self.dir.into(),
            clock: self.clock,
            deadline: self.deadline,
            expires: self.grant.expires.min(row.at + 1800),
            selection: row.selection.clone(),
        };
        let order = json!({"v":1,"repo":s.repo,"target":s.target,"workId":row.work,"base":row.base,
            "files":[api.file],"criteria":api.criteria(),"goal":entry.rule.hypothesis,
            "problem":format!("{}。{}。影響 {} 件",entry.rule.audience,entry.rule.refute,row.impact),
            "nonGoals":"指定の戻り式、有効入力の範囲以外を変更しない"});
        ensure!(contract::valid_order(&order), "ORDER");
        let profile_digest = &self.grant.assets["profiles"][&row.id];
        let tests = api.suites();
        let mutations = api.mutations();
        let assets = json!({
            "spec":{"instruction":digest(permit.instruction().as_bytes()),"delegation":self.authority,
                "selection":row.selection,"profile":profile_digest},
            "tests":{"cases":hash(&tests),"witness":hash(&mutations)},
            "verifier":{"api":self.grant.assets["verifier"],"checks":self.grant.assets["checks"],"grammar":self.grant.assets["grammar"]},
            "dependencies":{"lock":self.grant.assets["dependencies"]},
            "environment":{"mock":hash(&json!(["qualification","node-module-typescript",s.version,s.generation]))}
        });
        let inputs: serde_json::Map<String, Value> = assets
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.clone(), json!(hash(v))))
            .collect();
        let expires = self.grant.expires.min(row.at + 1800);
        let change_class = if api.behavior.starts_with("threshold-") {
            "inventory"
        } else {
            "navigation"
        };
        let mut plan = json!({"orderDigest":hash(&order),"allow":[api.file],"epoch":s.version,"app":42,
            "profileDigest":profile_digest,"inputs":inputs,"tests":tests,"mutations":mutations,
            "qualification":{"changeClass":change_class,"configDigest":profile_digest,"generation":s.generation,
            "issuedAt":self.grant.issued,"expiresAt":self.grant.expires,"maxGap":s.max_delay_seconds,
            "schedule":[{"id":"check","start":self.grant.issued,"deadline":self.grant.expires}]}});
        plan["policyDigest"] = json!(contract::policy_digest(&plan));
        let request = json!({"type":"approval","mode":"qualification","start":"onApproval","order":order,
            "plan":plan,"owner":"authorizer","expiresAt":expires,"ticket":row.id,
            "previous":null,"lists":assets,"revision":hash(&assets)});
        let revision = json!({"plan":{"observation":{"durationSeconds":s.observation_seconds,
            "goal":entry.rule.goal,"version":s.version,"profile":profile_digest,"source":"merged-api"}}});
        Ok(Profile {
            base: row.base.clone(),
            permit: Some(permit),
            request,
            revision,
        })
    }
}
