use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::{
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

fn read_input() -> Result<String> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    Ok(text)
}

fn run() -> Result<Value> {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().unwrap_or_default())
        .collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["inspect-merge", base, head, merge] => {
            swdf::github::inspect_merge(Path::new("."), base, head, merge)
        }
        ["worker", "--local"] => swdf::autonomy::run_local(),
        #[cfg(unix)]
        ["worker", "--plan", path, rest @ ..] => {
            swdf::autonomy::Worker::run_plan(Path::new(path), rest)
        }
        #[cfg(unix)]
        ["worker", "--self"] => swdf::autonomy::Worker::maintain_self(None),
        #[cfg(unix)]
        ["worker", "--self", "--apply", base] => swdf::autonomy::Worker::maintain_self(Some(base)),
        #[cfg(unix)]
        ["worker", "--profile", path] => swdf::autonomy::Worker::run_profile(Path::new(path), None),
        #[cfg(unix)]
        ["worker", "--profile", path, "--apply", base] => {
            swdf::autonomy::Worker::run_profile(Path::new(path), Some(base))
        }
        ["demo"] => swdf::demo::run(false),
        ["demo", "--multi"] => swdf::demo::run(true),
        ["demo", ..] => bail!("usage: swdf demo [--multi]"),
        ["order"] => {
            let order = swdf::call("parseOrder", &[read_input()?.into()])?;
            ensure!(!order.is_null(), "INVALID_ORDER");
            Ok(order)
        }
        ["gate"] => swdf::assess_snapshot(&read_input()?).map_err(anyhow::Error::msg),
        ["execute"] => swdf::runner::execute(&serde_json::from_str(&read_input()?)?),
        ["static-check"] => {
            swdf::candidate::static_check::run(&serde_json::from_str(&read_input()?)?)
        }
        _ => bail!(
            "usage: swdf gate | order | execute | static-check | worker --local | worker --plan FILE [--base BASE [--edits FILE | --verify DIGEST [--write]]] | worker --profile FILE [--apply BASE] | worker --self [--apply BASE] | demo [--multi] | inspect-merge BASE HEAD MERGE"
        ),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
