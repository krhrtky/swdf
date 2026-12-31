use super::run;
use crate::watch::{Program, Role};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, io::Read, process::Command};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    pub file: String,
    pub old: String,
    pub new: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Proposal {
    pub edits: Vec<Edit>,
}

pub(super) fn expression(prompt: &str) -> Result<String> {
    let schema = json!({"type":"object","properties":{"expression":{"type":"string"}},
        "required":["expression"],"additionalProperties":false});
    let answer: Value = serde_json::from_slice(&generate(prompt, &schema, 180)?)?;
    Ok(answer["expression"].as_str().unwrap_or_default().to_owned())
}

pub(super) fn propose(prompt: &str, prepared: Option<Vec<u8>>) -> Result<Proposal> {
    let schema = json!({
        "type": "object",
        "required": ["edits"],
        "additionalProperties": false,
        "properties": {
            "edits": {
                "type": "array",
                "minItems": 1,
                "items": {
                    "type": "object",
                    "required": ["file", "old", "new"],
                    "additionalProperties": false,
                    "properties": {
                        "file": {"type": "string"},
                        "old": {"type": "string"},
                        "new": {"type": "string"}
                    }
                }
            }
        }
    });
    let bytes = match prepared {
        Some(bytes) => bytes,
        None => generate(prompt, &schema, 600)?,
    };
    let answer: Value = serde_json::from_slice(&bytes)?;
    ensure!(
        jsonschema::validator_for(&schema)?.is_valid(&answer),
        "CODEX_ANSWER"
    );
    Ok(serde_json::from_slice(&bytes)?)
}

fn generate(prompt: &str, schema: &Value, timeout: u64) -> Result<Vec<u8>> {
    const MAX_ANSWER: usize = 256 * 1024;
    let workspace = tempfile::tempdir()?;
    let dir = workspace.path();
    fs::write(dir.join("schema.json"), schema.to_string())?;
    let mut cmd = Command::new("codex");
    cmd.current_dir(dir)
        .env_clear()
        .env("HOME", std::env::var("HOME")?)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .args([
            "exec",
            "--ignore-user-config",
            "--no-read-memories",
            "--no-subagents",
            "--skip-git-repo-check",
            "--ephemeral",
            "--sandbox",
            "read-only",
            "--web-search",
            "disabled",
            "--effort",
            "low",
            "--output-schema",
            "schema.json",
            "--output-last-message",
            "answer.json",
            "-",
        ]);
    run(
        &mut cmd,
        Some(prompt.as_bytes()),
        timeout,
        "CODEX",
        Program::Codex,
        Role::Model,
    )?;
    let mut answer = Vec::new();
    fs::File::open(dir.join("answer.json"))?
        .take((MAX_ANSWER + 1) as u64)
        .read_to_end(&mut answer)?;
    ensure!(answer.len() <= MAX_ANSWER, "CODEX_ANSWER_SIZE");
    Ok(answer)
}
