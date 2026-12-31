use super::{Issue, run};
use anyhow::{Result, ensure};
use regex::Regex;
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

fn profile(issue: Issue) -> (&'static str, &'static str, &'static str) {
    match issue {
        Issue::Arguments => (
            "std::env::args().skip(1).collect()",
            "Return Vec<String>. Preserve all valid Unicode argument values and positions. Reject a non-Unicode argument by representing only that argument as an empty String, so the existing SHA validator rejects it. Do not panic or skip arguments. Use a single map closure with parameter arg over args_os, skipping only argv[0].",
            "std env args_os skip map arg into_string unwrap_or_default unwrap_or_else String new collect _",
        ),
        Issue::Input => (
            "io::stdin().read_to_string(&mut text)?",
            "Keep reading stdin into the initially empty String text. Convert only ErrorKind::InvalidData to an empty read (Ok(0)) so the existing JSON parsers reject the input. Propagate all other errors using ?. Use or_else with a closure parameter err. Return the byte count.",
            "io stdin read_to_string mut text or_else err if else kind ErrorKind InvalidData Ok Err",
        ),
    }
}

fn replace(source: &str, issue: Issue, expression: &str) -> Result<String> {
    let (old, _, vocabulary) = profile(issue);
    ensure!(source.matches(old).count() == 1, "SOURCE_CHANGED");
    let allowed = Regex::new(r"\A[a-zA-Z_01.():|{},&?= >\n\t]+\z")?;
    ensure!(
        expression.len() <= 512 && allowed.is_match(expression),
        "EXPRESSION"
    );
    for word in Regex::new("[A-Za-z_]+")?.find_iter(expression) {
        ensure!(
            vocabulary.split_whitespace().any(|w| w == word.as_str()),
            "VOCABULARY"
        );
    }
    let compact: String = expression.split_whitespace().collect();
    let scoped = match issue {
        Issue::Arguments => {
            compact.starts_with("std::env::args_os().skip(1).map(|arg|")
                && compact.ends_with(".collect()")
                && compact.matches("args_os").count() == 1
        }
        Issue::Input => {
            compact.starts_with("io::stdin().read_to_string(&muttext).or_else(|err|")
                && compact.ends_with(")?")
                && compact.matches("stdin").count() == 1
        }
    };
    ensure!(scoped && !compact.contains(".."), "EXPRESSION_SCOPE");
    Ok(source.replacen(old, expression.trim(), 1))
}

pub(super) fn implement(source: &str, issue: Issue) -> Result<String> {
    let (old, goal, vocabulary) = profile(issue);
    ensure!(source.matches(old).count() == 1, "SOURCE_CHANGED");
    let prompt = format!(
        "Implement a Rust CLI bug fix. No tools or file operations. Return only the replacement Rust expression in the expression field, no semicolon, comments, macros, strings, type annotations or Markdown.\nCurrent expression: {old}\n{goal}\nUse only these identifiers: {vocabulary}. No imports.\nContext:\n{source}"
    );
    replace(source, issue, &expression(&prompt)?)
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
    run(&mut cmd, Some(prompt.as_bytes()), timeout, "CODEX")?;
    let mut answer = Vec::new();
    fs::File::open(dir.join("answer.json"))?
        .take((MAX_ANSWER + 1) as u64)
        .read_to_end(&mut answer)?;
    ensure!(answer.len() <= MAX_ANSWER, "CODEX_ANSWER_SIZE");
    Ok(answer)
}

#[test]
fn candidate_expression_cannot_change_dispatch_or_access_the_host() {
    let old = profile(Issue::Arguments).0;
    let source = format!("let args: Vec<_> = {old};");
    for body in [
        "std::env::var(\"HOME\")",
        "unsafe {{}}",
        "arg); return Ok(1); (arg",
        "loop {{}}",
        "arg.unwrap()",
    ] {
        let expression = format!("std::env::args_os().skip(1).map(|arg|{body}).collect()");
        assert!(replace(&source, Issue::Arguments, &expression).is_err());
    }
    assert!(replace("changed", Issue::Input, "0").is_err());
}
