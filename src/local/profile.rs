use super::checks;
use crate::{
    contract::{self, canonical, hash},
    pager,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::signature::{self, Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const START: u64 = 1_800_000_100;
pub const EXPIRY: u64 = START + 1800;
pub const CAP: u64 = 5;
pub const BUDGET: u64 = 15;
const INSTRUCTION: &str = "承認対象の canNext の戻り式だけを変更し、回答スキーマに従ってください。使用可能な値は p, n, 整数1〜21。比較 === !== < <= > >= と真偽値、! && ||、真偽式の括弧のみ。ASCII 1024バイト、ネスト64まで。";
const LIMIT: usize = 65536;

pub fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn mock_key(role: &str) -> Ed25519KeyPair {
    let seed = Sha256::digest(format!("SWDF public local fixture only / {role}"));
    Ed25519KeyPair::from_seed_unchecked(&seed).unwrap()
}

pub fn sign(data: &Value, role: &str) -> Value {
    let signature = mock_key(role).sign(&canonical(data));
    json!({"data":data,"signature":STANDARD.encode(signature)})
}

pub fn receipt(binding: &str, digest: &str) -> Value {
    json!({"type":"receipt","binding":binding,"receiptDigest":digest})
}

pub fn confirm_receipt(envelope: &Value, expected: &Value) -> Result<()> {
    ensure!(&envelope["data"] == expected, "RECEIPT");
    let bytes = STANDARD.decode(envelope["signature"].as_str().context("RECEIPT")?)?;
    signature::UnparsedPublicKey::new(
        &signature::ED25519,
        mock_key("verifier").public_key().as_ref(),
    )
    .verify(&canonical(expected), &bytes)
    .map_err(|_| anyhow::anyhow!("RECEIPT_SIGNATURE"))
}

pub fn join(parts: &[&[u8]], limit: usize) -> Result<Vec<u8>> {
    ensure!(
        !parts.is_empty()
            && parts
                .iter()
                .all(|p| !p.is_empty() && std::str::from_utf8(p).is_ok()),
        "MISSING_INPUT"
    );
    let input = parts.join(&b'\n');
    ensure!(input.len() <= limit, "INPUT_LIMIT");
    Ok(input)
}

pub struct Profile {
    pub request: Value,
    pub revision: Value,
    pub base: String,
    pub permit: Option<super::autonomy::Permit>,
}

pub(super) struct Live {
    pub now: u64,
    pub epoch: u64,
    pub inputs: Value,
}

pub(super) fn inputs(assets: &Value) -> Value {
    Value::Object(
        assets
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, list)| (name.clone(), json!(hash(list))))
            .collect(),
    )
}

fn local_assets(revision: &Value, tests: &Value) -> Value {
    json!({
        "spec":{"instruction":digest(INSTRUCTION.as_bytes()),"revision":hash(revision)},
        "tests":{"cases":hash(tests),"witness":hash(&revision["plan"]["mutations"])},
        "verifier":{"checks":digest(include_bytes!("checks.rs")),"pager":digest(include_bytes!("../pager.rs")),
                     "grammar":digest(include_bytes!("../pager/expression.rs"))},
        "dependencies":{"lock":digest(include_bytes!("../../Cargo.lock"))},
        "environment":{"mock":hash(&json!(["local",START,"node-module-typescript"]))}
    })
}

impl Profile {
    pub fn new(base: &str) -> Result<Self> {
        let revision = contract::parse(include_bytes!(
            "../../verification/fixtures/pager-revision.json"
        ))?;
        validate_revision(&revision)?;
        let mut order = revision["order"].clone();
        order["base"] = json!(base);
        let tests = checks::suites(&revision["plan"])?;
        let assets = local_assets(&revision, &tests);
        let inputs = inputs(&assets);
        let config = hash(&json!([inputs, INSTRUCTION, LIMIT, CAP, BUDGET]));
        let mut plan = json!({
            "orderDigest":hash(&order),"allow":order["files"],"epoch":1,"app":42,
            "profileDigest":config,"inputs":inputs,"tests":tests,"mutations":revision["plan"]["mutations"],
            "qualification":{"changeClass":"navigation","configDigest":config,"generation":1,
                "issuedAt":START-100,"expiresAt":EXPIRY,"maxGap":120,
                "schedule":[{"id":"check","start":START-90,"deadline":START-10}]}
        });
        plan["policyDigest"] = json!(contract::policy_digest(&plan));
        let request = json!({"type":"approval","mode":"local","start":"onApproval","order":order,
           "plan":plan,"owner":"mock-maintainer","expiresAt":EXPIRY,"ticket":"PAGER-17",
           "previous":null,"lists":assets,"revision":hash(&assets)});
        Ok(Self {
            request,
            revision,
            base: base.to_owned(),
            permit: None,
        })
    }

    pub fn plan(&self) -> &Value {
        &self.request["plan"]
    }

    pub(super) fn local_live(&self, now: u64, approval: &Value) -> Result<Live> {
        let tests = checks::suites(&self.revision["plan"])?;
        Ok(Live {
            now,
            epoch: approval["data"]["plan"]["epoch"]
                .as_u64()
                .context("MISSING_EPOCH")?,
            inputs: inputs(&local_assets(&self.revision, &tests)),
        })
    }

    pub fn health(&self, now: u64) -> Value {
        if let Some(permit) = &self.permit {
            return permit.health(self, now);
        }
        let config = &self.plan()["qualification"]["configDigest"];
        json!({"repo":101,"target":"main","generation":1,"changeClass":"navigation",
            "configDigest":config,"now":now,"trustedClock":true,"monitorAt":START,"state":"HEALTHY",
            "evidenceAuthenticated":true,"runs":[{"id":"check","completedAt":START-20,
              "trigger":"SCHEDULED","authenticated":true,"configDigest":config,"generation":1,"verdict":"PASS"}]})
    }

    pub fn input(&self, a: usize, previous: Value) -> Result<Vec<u8>> {
        if let Some(permit) = &self.permit {
            let mut payload = permit.api.input();
            payload["order"] = self.request["order"].clone();
            payload["attempt"] = json!(a);
            payload["previous"] = previous;
            return join(
                &[permit.instruction().as_bytes(), &canonical(&payload)],
                LIMIT,
            );
        }
        let payload = json!({
            "order":self.request["order"],"attempt":a,"base":{"src/pager.ts":checks::source(checks::ORIGINAL)},
            "edits":[{"file":"src/pager.ts","method":"canNext",
                "parameters":[{"name":"p","type":"number"},{"name":"n","type":"number"}],
                "returnType":"boolean","prefix":pager::PREFIX,"suffix":pager::SUFFIX}],
            "publicCases":self.revision["plan"]["publicCases"],"previous":previous
        });
        ensure!(
            digest(INSTRUCTION.as_bytes()) == self.request["lists"]["spec"]["instruction"],
            "MISSING_INPUT"
        );
        join(&[INSTRUCTION.as_bytes(), &canonical(&payload)], LIMIT)
    }
}

pub(super) fn validate_revision(revision: &Value) -> Result<()> {
    let order = &revision["order"];
    let plan = &revision["plan"];
    ensure!(
        revision["supersedes"] == "101/PAGER-17"
            && revision["status"] == "REAPPROVAL_REQUIRED"
            && order["repo"] == 101
            && order["target"] == "main"
            && order["workId"] == "PAGER-17-R2"
            && order["files"] == json!(["src/pager.ts"])
            && contract::valid_order(order),
        "ORDER"
    );
    ensure!(
        plan["domain"] == json!({"min":1,"max":21,"integersOnly":true})
            && plan["outside"] == "preserve-base",
        "DOMAIN"
    );
    for (i, id, case, p, expected) in [
        (0, "AC-1", "last-two", 2, false),
        (1, "AC-2", "first-of-two", 1, true),
    ] {
        ensure!(
            order["criteria"][i]["id"] == id
                && plan["publicCases"][i]
                    == json!({"id":id,"caseId":case,"file":"src/pager.ts",
                "method":"canNext","args":[p,2],"expected":expected}),
            "PUBLIC_CASE"
        );
    }
    ensure!(
        order["criteria"].as_array().unwrap().len() == 2
            && plan["publicCases"]
                .as_array()
                .is_some_and(|cases| cases.len() == 2)
            && plan["runtime"]
                == json!([{"id":"last-disabled","args":[3,3],"expected":3},
            {"id":"forward-enabled","args":[20,21],"expected":21}]),
        "RUNTIME_PLAN"
    );
    ensure!(
        plan["mutations"]
            == json!({"bad-boundary":{"suite":"private-AC-1","caseId":"last-twenty-one"},
           "always-off":{"suite":"private-AC-2","caseId":"penultimate"}}),
        "MUTATION_PLAN"
    );
    ensure!(
        plan["observation"]
            == json!({"durationSeconds":604800,"minimumLastPageViews":100,
        "maxInvalidTransitions":0,"requiresForwardSuccess":true}),
        "OBSERVATION_PLAN"
    );
    Ok(())
}

impl Profile {
    pub fn file(&self) -> &str {
        self.request["order"]["files"][0].as_str().unwrap()
    }
    pub fn key(&self) -> String {
        let order = &self.request["order"];
        format!("{}/{}", order["repo"], order["workId"].as_str().unwrap())
    }
    pub fn feedback(&self) -> Result<Vec<(&'static str, String)>> {
        let Some(permit) = &self.permit else {
            return Ok(vec![
                (
                    "AC-1",
                    "最終ページで canNext の期待は false、実測は true。".into(),
                ),
                (
                    "AC-2",
                    "途中のページで canNext の期待は true、実測は false。".into(),
                ),
            ]);
        };
        let public = permit.api.input();
        let cases = public["publicCases"].as_array().context("MISSING_CASES")?;
        ["AC-1", "AC-2"]
            .into_iter()
            .map(|id| {
                let case = cases
                    .iter()
                    .find(|v| v["id"] == id)
                    .context("MISSING_CASE")?;
                let expected = case["expected"].as_bool().context("EXPECTED_BOOLEAN")?;
                Ok((
                    id,
                    format!(
                        "{} の期待は {expected}、実測は {}。",
                        permit.api.method, !expected
                    ),
                ))
            })
            .collect()
    }
    pub fn signer(&self) -> &'static str {
        if self.permit.is_some() {
            "authorizer"
        } else {
            "maintainer"
        }
    }
    pub fn pr(&self) -> u64 {
        self.permit.as_ref().map_or(17, |p| p.number)
    }
    pub fn expression<'a>(&self, answer: &'a Value) -> Result<&'a str> {
        match &self.permit {
            Some(p) => p.api.expression(answer),
            None => checks::expression(answer),
        }
    }
    pub fn source(&self, expr: &str) -> Result<String> {
        if let Some(p) = &self.permit {
            return Ok(p.api.source(expr));
        }
        pager::verify(expr)?;
        Ok(checks::source(expr))
    }
    pub fn preflight(&self, src: &str) -> Result<()> {
        match &self.permit {
            Some(p) => p.api.preflight(src),
            None => checks::preflight(src),
        }
    }
    pub fn verify_candidate(&self, src: &str) -> Result<checks::Verdict> {
        match &self.permit {
            Some(p) => p.api.verify(src, self.plan()),
            None => checks::verify(src, self.plan()),
        }
    }
    pub fn proof(&self, binding: &str, evidence: &Value) -> Result<Value> {
        match &self.permit {
            Some(p) => p.api.proof(self.plan(), binding, evidence),
            None => checks::proof(self.plan(), binding, evidence),
        }
    }
}
