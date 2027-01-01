use super::super::{checks::api::Api, profile::digest};
use super::*;
use crate::discovery::delegated::Rule;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Settings {
    pub mode: String,
    #[serde(default, deserialize_with = "numeric_id")]
    pub repo: u64,
    #[serde(
        default,
        deserialize_with = "specified",
        skip_serializing_if = "Option::is_none"
    )]
    pub repository: Option<String>,
    pub target: String,
    pub source: String,
    pub version: u64,
    pub generation: u64,
    pub interval_seconds: u64,
    #[serde(default = "default_issue_retry")]
    pub issue_retry_seconds: u64,
    #[serde(default = "default_issue_retry_max")]
    pub issue_retry_max_seconds: u64,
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
    #[serde(
        default,
        deserialize_with = "specified",
        skip_serializing_if = "Option::is_none"
    )]
    pub issue: Option<IssueRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_write: Option<GithubWrite>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_repository: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum GithubWrite {
    Comment,
    CreateAndComment,
}

fn default_issue_retry() -> u64 {
    60
}

fn default_issue_retry_max() -> u64 {
    3600
}

fn specified<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    value: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(value).map(Some)
}

fn numeric_id<'de, D: serde::Deserializer<'de>>(value: D) -> std::result::Result<u64, D::Error> {
    std::num::NonZeroU64::deserialize(value).map(std::num::NonZeroU64::get)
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<String>,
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
    pub(super) origin: Origin,
    pub(super) deadline: u64,
    pub(super) expires: u64,
    pub(super) selection: String,
    max_age_seconds: u64,
    pub(super) read_issue: IssueReader,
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
    pub fn bind(&mut self) -> Result<()> {
        if let Some(name) = &self.repository {
            crate::discovery::repository_parts(name).context("INVALID_DEVELOPMENT_REPOSITORY")?;
        }
        for entry in &mut self.profiles {
            if entry.issue.is_none()
                && entry.github_write.is_none()
                && entry.report_repository.is_none()
            {
                continue;
            }
            let name = self
                .repository
                .as_deref()
                .context("DEVELOPMENT_REPOSITORY_REQUIRED")?;
            if let Some(issue) = &mut entry.issue {
                ensure!(
                    issue.repository.is_empty() || issue.repository.eq_ignore_ascii_case(name),
                    "DEVELOPMENT_REPOSITORY_MISMATCH"
                );
                issue.repository = name.into();
            }
            if let Some(explicit) = &entry.report_repository {
                ensure!(
                    name.eq_ignore_ascii_case(explicit),
                    "DEVELOPMENT_REPOSITORY_MISMATCH"
                );
            }
            ensure!(
                matches!(
                    (&entry.github_write, &entry.issue, &entry.report_repository),
                    (None, _, None)
                        | (Some(GithubWrite::Comment), Some(_), _)
                        | (Some(GithubWrite::CreateAndComment), None, _)
                ),
                "INVALID_GITHUB_WRITE_SCOPE"
            );
            entry.report_repository = None;
        }
        self.validate()
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.mode == "qualification"
                && self.target == "main"
                && (self.repo > 0 || self.repository.is_some())
                && self.version > 0
                && self.generation > 0
                && verified_id(&self.source),
            "SCOPE"
        );
        ensure!(
            (1..=86400).contains(&self.interval_seconds)
                && (1..=86400).contains(&self.issue_retry_seconds)
                && (self.issue_retry_seconds..=86400).contains(&self.issue_retry_max_seconds)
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
        let mut issues = BTreeSet::new();
        let rules = self
            .profiles
            .iter()
            .map(|entry| entry.rule.clone())
            .collect::<Vec<_>>();
        delegated::validate_rules(&rules)?;
        for entry in &self.profiles {
            let r = &entry.rule;
            if let Some(issue) = &entry.issue {
                issue.validate()?;
                ensure!(issues.insert(issue.number), "DUPLICATE_GITHUB_ISSUE");
            }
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
            "issue":digest(include_bytes!("issue.rs")),
            "publication":digest(include_bytes!("../../discovery/publication.rs")),
            "feedback":digest(include_bytes!("feedback.rs")),
            "publisher":digest(include_bytes!("publisher.rs")),
            "registry":digest(include_bytes!("registry.rs")),
            "selector":digest(include_bytes!("../../assessment/selection.rs")),
            "observer":digest(include_bytes!("../../assessment/observation.rs")),
            "application":digest(include_bytes!("../application.rs")),
            "quint":{
                "models":digest(include_bytes!("../../quint/generated.rs")),
                "transitions":digest(include_bytes!("../../quint/mod.rs")),
                "values":digest(include_bytes!("../../quint/value.rs"))
            },
            "release":digest(include_bytes!("../release.rs")),"execution":digest(include_bytes!("execution.rs")),
            "git":digest(include_bytes!("../git.rs")),"scheduler":digest(include_bytes!("../autonomy.rs")),
            "ledger":digest(include_bytes!("../ledger.rs")),"driver":digest(include_bytes!("../../local.rs")),
            "policy":digest(include_bytes!("policy.rs")),"store":digest(include_bytes!("store.rs")),
            "profile":digest(include_bytes!("../profile.rs")),"gate":digest(include_bytes!("../../contract.rs")),
            "readiness":digest(include_bytes!("../../readiness.rs")),
            "wire":digest(include_bytes!("../../contract/wire.rs")),
            "schemas":{
                "approval":digest(include_bytes!("../../../domain/admission/approval.schema.json")),
                "contract":digest(include_bytes!("../../../domain/application/contract.schema.json")),
                "answer":digest(include_bytes!("../../../domain/factory/codex-answer.schema.json"))
            },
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
    pub fn while_active(&self, since: u64, write: impl FnOnce(u64) -> Result<()>) -> Result<u64> {
        Store::open(&self.root)?.while_active(self, since, write)
    }
    fn check_time(&self, since: u64, at: u64) -> Result<()> {
        ensure!(
            at >= since && at < self.expires && at < self.deadline,
            "OUT_OF_TIME"
        );
        Ok(())
    }
    fn active_order(&self, db: &Store, since: u64) -> Result<(u64, Assignment, Value)> {
        let at = self.now();
        self.check_time(since, at)?;
        db.allowed(&self.authority, at)?;
        let row = db.active()?.context("NO_RESERVATION")?;
        ensure!(
            row.number == self.number && row.selection == self.selection,
            "STALE_SELECTION"
        );
        let original = db.scan(Some(row.number))?;
        ensure!(hash(&original) == self.selection, "SELECTION_CHANGED");
        Ok((at, row, original))
    }
    pub(super) fn write_time(&self, db: &Store, since: u64) -> Result<u64> {
        let (time, _, original) = self.active_order(db, since)?;
        let source = db.recheck_source(&original);
        let checked = self.now();
        self.check_time(time, checked)?;
        source?.check_age(checked, self.max_age_seconds)?;
        Ok(checked)
    }
    fn lists(&self, grant: &Grant, row: &Assignment, tests: &Value, mutations: &Value) -> Value {
        let s = &grant.settings;
        json!({
            "spec":{"instruction":digest(self.instruction().as_bytes()),"delegation":self.authority,
                "selection":row.selection,"profile":grant.assets["profiles"][&row.id]},
            "tests":{"cases":hash(tests),"witness":hash(mutations)},
            "verifier":{"api":grant.assets["verifier"],"checks":grant.assets["checks"],"grammar":grant.assets["grammar"]},
            "dependencies":{"lock":grant.assets["dependencies"]},
            "environment":{"mock":hash(&json!(["qualification","node-module-typescript",s.version,s.generation]))}
        })
    }
    pub fn guard(&self, now: u64) -> Result<profile::Live> {
        let db = Store::open(&self.root)?;
        let (time, row, original) = self.active_order(&db, now)?;
        let signed = db.sealed()?;
        ensure!(hash(&signed) == self.authority, "DELEGATION_CHANGED");
        let grant: Grant = serde_json::from_value(signed["data"].clone())?;
        self.origin.check(&grant, self.deadline.min(self.expires))?;
        let entry = grant.settings.entry(&row.id)?;
        ensure!(
            self.api == entry.api && grant.assets == grant.settings.assets(),
            "QUALIFICATION_CHANGED"
        );
        let lists = self.lists(&grant, &row, &entry.api.suites(), &entry.api.mutations());
        let reference = grant.reference(entry, &db)?;
        ensure!(
            reference.is_some() || entry.github_write.is_none(),
            "UNBOUND_GITHUB_ISSUE"
        );
        if let Some(issue) = &reference {
            let current = grant.assess(
                entry,
                issue,
                self.read_issue,
                self.deadline.min(self.expires),
            );
            db.recheck_issue(&row, &original, current, self.now())?;
        }
        let checked = self.now();
        self.check_time(time, checked)?;
        db.allowed(&self.authority, checked)?;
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
            checked,
            grant.settings.max_age_seconds,
            &rules,
            &BTreeMap::new(),
        )?;
        ensure!(batch.snapshot == original["source"], "SOURCE_CHANGED");
        let sim = simulation(&self.root)?;
        db.check_signals(&sim, checked)?;
        ensure!(
            (!sim.changed_sha || self.sim.changed_sha) && (!sim.failed_ci || self.sim.failed_ci),
            "CI_CHANGED"
        );
        Ok(profile::Live {
            now: checked,
            epoch: grant.settings.version,
            inputs: profile::inputs(&lists),
        })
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
            origin: self.origin,
            deadline: self.deadline,
            expires: self.grant.expires.min(row.at + 1800),
            selection: row.selection.clone(),
            max_age_seconds: s.max_age_seconds,
            read_issue: self.read_issue,
        };
        let order = json!({"v":1,"repo":s.repo,"target":s.target,"workId":row.work,"base":row.base,
            "files":[api.file],"criteria":api.criteria(),"goal":entry.rule.hypothesis,
            "problem":format!("{}。{}。影響 {} 件",entry.rule.audience,entry.rule.refute,row.impact),
            "nonGoals":"指定の戻り式、有効入力の範囲以外を変更しない"});
        ensure!(contract::valid_order(&order), "ORDER");
        let profile_digest = &self.grant.assets["profiles"][&row.id];
        let tests = api.suites();
        let mutations = api.mutations();
        let assets = permit.lists(&self.grant, row, &tests, &mutations);
        let inputs = profile::inputs(&assets);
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
