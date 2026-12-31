#[cfg(feature = "typescript")]
pub mod authority;
pub mod autonomy;
#[cfg(feature = "typescript")]
pub mod candidate;
pub mod candidate_git;
#[cfg(feature = "typescript")]
pub mod demo;
#[cfg(feature = "typescript")]
mod evidence;
#[cfg(feature = "typescript")]
pub mod factory;
mod gate;
pub mod github;
pub mod github_local;
pub mod github_rest;
#[cfg_attr(not(feature = "typescript"), path = "governance/values.rs")]
pub mod governance;
#[cfg(feature = "typescript")]
mod individual;
pub mod integrity;
pub mod ledger;
mod order;
#[cfg(feature = "typescript")]
pub mod readiness;
#[cfg(not(feature = "typescript"))]
mod readiness {
    pub(crate) mod outcome;
}
mod requirements;
#[cfg_attr(not(feature = "typescript"), path = "runner/process.rs")]
pub mod runner;
#[cfg(feature = "typescript")]
pub mod verifier;
pub mod watch;
mod workflow;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::LazyLock};

static SCHEMAS: LazyLock<HashMap<&str, jsonschema::Validator>> = LazyLock::new(|| {
    let root: Value = serde_json::from_str(include_str!("../spec/contract.schema.json")).unwrap();
    ["root", "order", "plan", "qualification", "health", "proof"]
        .into_iter()
        .map(|name| {
            let schema = if name == "root" {
                root.clone()
            } else {
                json!({"$defs":root["$defs"], "$ref":format!("#/$defs/{name}")})
            };
            (
                name,
                jsonschema::validator_for(&schema).expect("SWDF contract schema"),
            )
        })
        .collect()
});

pub fn valid(name: &str, input: &Value) -> bool {
    SCHEMAS
        .get(name)
        .is_some_and(|schema| schema.is_valid(input))
}

fn canonical(data: &Value, out: &mut String) {
    match data {
        Value::Object(map) => {
            // ECMAScript enumerates array-index property names before the other sorted keys.
            let mut keys: Vec<_> = map.keys().collect();
            keys.sort_by_key(|key| {
                let index = key.parse::<u32>().ok().filter(|n| &n.to_string() == *key);
                (index.unwrap_or(u32::MAX), key.as_str())
            });
            out.push('{');
            for (i, key) in keys.into_iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).unwrap());
                out.push(':');
                canonical(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        _ => out.push_str(&data.to_string()),
    }
}

#[must_use]
pub fn canonical_json(data: &Value) -> String {
    let mut bytes = String::new();
    canonical(data, &mut bytes);
    bytes
}

pub fn digest(data: &Value) -> String {
    format!("{:x}", Sha256::digest(canonical_json(data)))
}

pub fn key_of(order: &Value) -> String {
    format!(
        "{}/{}",
        order["repo"],
        order["workId"].as_str().unwrap_or_default()
    )
}

pub fn call(op: &str, args: &[Value]) -> anyhow::Result<Value> {
    decide(op, args).map_err(anyhow::Error::msg)
}

pub fn decide(op: &str, args: &[Value]) -> Result<Value, String> {
    match op {
        "parseOrder" => Ok(args
            .first()
            .and_then(Value::as_str)
            .and_then(order::parse)
            .unwrap_or(Value::Null)),
        "gate" | "lookup" | "checkPlan" | "checkParent" | "checkEvidence" | "validSchedule"
        | "qualified" | "policyDigest" | "binding" | "receiptDigest" => gate::decide(op, args),
        #[cfg(feature = "typescript")]
        name if name.starts_with("evidence.") => evidence::decide(name, args),
        #[cfg(not(feature = "typescript"))]
        name if name.starts_with("evidence.") => Err("TYPESCRIPT_DISABLED".into()),
        name if name.starts_with("workflow.") => workflow::decide(name, args),
        _ => requirements::decide(op, args),
    }
}

pub fn assess_snapshot(text: &str) -> Result<Value, String> {
    let snapshot = order::decode(text).ok_or("FORMAT")?;
    gate::decide("gate", &[snapshot])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approved_snapshot_and_mismatched_parent() {
        let input = include_str!("../spec/example.json");
        assert_eq!(assess_snapshot(input).unwrap(), "ALLOW_INTENT");
        let mut snapshot = order::decode(input).unwrap();
        snapshot["candidate"]["parents"] = json!(["f".repeat(40)]);
        assert_eq!(assess_snapshot(&snapshot.to_string()).unwrap(), "PARENT");
    }
}
