use crate::{call, canonical_json, digest, ledger::Ledger};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    rand::SystemRandom,
    signature::{self, Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path, sync::OnceLock};

pub fn generate_key() -> Result<Ed25519KeyPair> {
    let bytes = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .ok()
        .context("KEY_GENERATION")?;
    Ed25519KeyPair::from_pkcs8(bytes.as_ref())
        .ok()
        .context("KEY_GENERATION")
}
pub fn public_key(key: &Ed25519KeyPair) -> String {
    STANDARD.encode(key.public_key().as_ref())
}
pub fn seal(key: &Ed25519KeyPair, data: &Value) -> Value {
    json!({"data":data,"signature":STANDARD.encode(key.sign(canonical_json(data).as_bytes()).as_ref())})
}
fn decode(value: &Value) -> Result<Vec<u8>> {
    STANDARD
        .decode(value.as_str().context("AUTHENTICATION")?)
        .context("AUTHENTICATION")
}
pub fn validate_keys(keys: &Value) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    for role in ["maintainer", "monitor", "verifier"] {
        let key = decode(&keys[role])?;
        ensure!(key.len() == 32 && seen.insert(key), "KEY_SEPARATION");
    }
    Ok(())
}
pub fn authenticate(keys: &Value, role: &str, kind: &str, envelope: &Value) -> Result<Value> {
    let data = &envelope["data"];
    ensure!(data["type"] == kind, "AUTHENTICATION");
    let key = signature::UnparsedPublicKey::new(&signature::ED25519, decode(&keys[role])?);
    key.verify(
        canonical_json(data).as_bytes(),
        &decode(&envelope["signature"])?,
    )
    .ok()
    .context("AUTHENTICATION")?;
    Ok(data.clone())
}

pub fn timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|t| t.as_secs())
        .unwrap_or(0)
}

#[cfg(unix)]
fn version(metadata: &fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!(
        "{}/{}/{}/{}",
        metadata.dev(),
        metadata.ino(),
        metadata.ctime(),
        metadata.ctime_nsec()
    )
}
#[cfg(not(unix))]
fn version(metadata: &fs::Metadata) -> String {
    format!(
        "{:?}/{:?}/{}",
        metadata.created(),
        metadata.modified(),
        metadata.len()
    )
}
fn file_digest(path: &Path) -> Result<(String, String)> {
    let before = fs::symlink_metadata(path).context("MANIFEST")?;
    ensure!(before.is_file() && before.len() > 0, "MANIFEST");
    let mut hasher = Sha256::new();
    let mut file = fs::File::open(path)?;
    let bytes = std::io::copy(&mut file, &mut hasher)?;
    let after = version(&fs::symlink_metadata(path)?);
    ensure!(
        bytes == before.len() && version(&before) == after,
        "UNSTABLE"
    );
    Ok((format!("{:x}", hasher.finalize()), after))
}

fn running_binary() -> Result<&'static (String, String)> {
    static LOADED: OnceLock<(String, String)> = OnceLock::new();
    let exe = std::env::current_exe()?;
    if LOADED.get().is_none() {
        let _ = LOADED.set(file_digest(&exe)?);
    }
    let runtime = LOADED.get().context("RESTART_REQUIRED")?;
    ensure!(
        runtime.1 == version(&fs::symlink_metadata(exe)?),
        "RESTART_REQUIRED"
    );
    Ok(runtime)
}

pub fn measure(config: &Value, material: &Value) -> Result<Value> {
    let binary = running_binary()?;
    let mut lists = json!({
        "spec":{"requirements":digest(material),"business":digest(&config["profile"]["business"])},
        "tests":{"plan":digest(&json!([config["tests"],config["mutations"]])),"profile":digest(&config["profile"])},
        "verifier":{"binary":binary.0,"schema":format!("{:x}",Sha256::digest(include_bytes!("../spec/contract.schema.json")))},
        "dependencies":{"lock":format!("{:x}",Sha256::digest(include_bytes!("../Cargo.lock")))},
        "environment":{"platform":digest(&json!([std::env::consts::OS,std::env::consts::ARCH])),
            "runtime":digest(&config["runtime"])}
    });
    let mut revisions = vec![json!(["verifier", "binary", binary.1])];
    if let Some(files) = config.get("files") {
        for (group, entries) in files.as_object().context("MANIFEST")? {
            ensure!(lists.get(group).is_some(), "MANIFEST");
            for (name, path) in entries.as_object().context("MANIFEST")? {
                ensure!(
                    !name.is_empty() && lists[group].get(name).is_none(),
                    "MANIFEST"
                );
                let (sum, rev) = file_digest(Path::new(path.as_str().context("MANIFEST")?))?;
                lists[group][name] = json!(sum);
                revisions.push(json!([group, name, rev]));
            }
        }
    }
    let mut inputs = json!({});
    for group in ["tests", "verifier", "dependencies", "environment"] {
        inputs[group] = json!(digest(&lists[group]));
    }
    let config_digest = digest(&json!([config, inputs]));
    inputs["spec"] = json!(digest(&lists["spec"]));
    Ok(
        json!({"configDigest":config_digest,"inputs":inputs,"lists":lists,"revision":digest(&json!(revisions))}),
    )
}

pub fn receipt_for(plan: &Value, candidate: &Value, proof: &Value) -> Result<Value> {
    Ok(
        json!({"type":"receipt","binding":call("binding",&[plan.clone(),candidate.clone()])?,
        "receiptDigest":call("receiptDigest",std::slice::from_ref(proof))?}),
    )
}

pub fn store_evidence(ledger: &Ledger, observation: &Value) -> Result<Value> {
    let proof = &observation["proof"];
    ensure!(proof.get("verified").is_none(), "SELF_ATTESTATION");
    let saved =
        json!({"proof":proof,"receipt":observation["receipt"],"failures":observation["failures"]});
    let reference = digest(&saved);
    ledger.atomic(|| {
        for (id, artifact) in observation["artifacts"].as_object().context("ARTIFACT")? {
            ensure!(digest(artifact) == *id, "ARTIFACT");
            ledger.put("artifact", id, artifact)?;
        }
        ledger.put("proof", &reference, &saved)?;
        ledger.put(
            "verification",
            proof["binding"].as_str().context("BINDING")?,
            &json!(reference),
        )?;
        Ok(json!(reference))
    })
}

pub fn observation(
    ledger: &Ledger,
    keys: &Value,
    plan: &Value,
    candidate: &Value,
    reference: &Value,
) -> Result<Value> {
    let mut saved = ledger.get("proof", reference.as_str().context("PROOF")?)?;
    ensure!(!saved.is_null() && digest(&saved) == *reference, "PROOF");
    let proof = &saved["proof"];
    let signed = authenticate(keys, "verifier", "receipt", &saved["receipt"])?;
    ensure!(
        signed == receipt_for(plan, candidate, proof)? && proof["binding"] == signed["binding"],
        "BINDING"
    );
    let mut artifacts = json!({});
    for group in ["reports", "mutations"] {
        for row in proof[group].as_array().context("INCOMPLETE")? {
            let id = row["artifact"].as_str().context("ARTIFACT")?;
            let record = ledger.get("artifact", id)?;
            ensure!(
                digest(&record) == id && record["binding"] == signed["binding"],
                "ARTIFACT"
            );
            artifacts[id] = record;
        }
    }
    saved["artifacts"] = artifacts;
    Ok(saved)
}
pub fn checked_proof(
    plan: &Value,
    candidate: &Value,
    profile: &Value,
    saved: &Value,
) -> Result<Value> {
    let mut proof = saved["proof"].clone();
    ensure!(saved["failures"] == json!([]), "INCOMPLETE");
    call(
        "evidence.verify",
        &[
            plan.clone(),
            candidate.clone(),
            profile.clone(),
            proof.clone(),
            saved["artifacts"].clone(),
        ],
    )?;
    proof["verified"] = json!(true);
    Ok(proof)
}
