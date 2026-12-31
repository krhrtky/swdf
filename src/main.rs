use anyhow::{Result, bail, ensure};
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

fn run() -> Result<ExitCode> {
    let args: Vec<_> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.into_string().unwrap_or_default())
        .collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    #[cfg(unix)]
    match args.as_slice() {
        ["tui", rest @ ..] if rest.len() <= 1 => {
            swdf::watch::tui(rest.first().copied())?;
            return Ok(ExitCode::SUCCESS);
        }
        ["--record", "worker", rest @ ..] => {
            use swdf::watch::{self, Mode};
            let mode = match rest {
                ["--self"] => Mode::SelfCheck,
                ["--local"] => Mode::Local,
                ["--plan", ..] => Mode::Plan,
                ["--profile", ..] => Mode::Profile,
                _ => Mode::Worker,
            };
            let apply = matches!(
                rest,
                ["--profile", _, "--apply", _]
                    | ["--plan", _, "--base", _, "--verify", _, "--write"]
            );
            return watch::record(mode, apply, || dispatch(&args[1..]));
        }
        _ => {}
    }
    dispatch(&args)
}

fn dispatch(args: &[&str]) -> Result<ExitCode> {
    let value = match args {
        ["inspect-merge", base, head, merge] => {
            swdf::github::inspect_merge(Path::new("."), base, head, merge)
        }
        ["worker", "--capabilities"] => {
            let languages: &[&str] = if cfg!(feature = "typescript") {
                &["rust", "typescript"]
            } else {
                &["rust"]
            };
            Ok(serde_json::json!({"default":"rust","languages":languages}))
        }
        #[cfg(feature = "typescript")]
        ["worker", "--local"] => swdf::autonomy::run_local(),
        #[cfg(not(feature = "typescript"))]
        ["worker", "--local"] | ["demo" | "execute" | "static-check", ..] => {
            bail!("TYPESCRIPT_DISABLED")
        }
        #[cfg(unix)]
        ["worker", "--plan", path, rest @ ..] => {
            swdf::autonomy::Worker::run_plan(Path::new(path), rest)
        }
        #[cfg(unix)]
        ["worker", "--self"] => swdf::autonomy::Worker::maintain_self(None),
        ["worker", "--self", "--apply", ..] => bail!("SELF_APPLY_REMOVED"),
        #[cfg(unix)]
        ["worker", "--profile", path] => swdf::autonomy::Worker::run_profile(Path::new(path), None),
        #[cfg(unix)]
        ["worker", "--profile", path, "--apply", base] => {
            swdf::autonomy::Worker::run_profile(Path::new(path), Some(base))
        }
        #[cfg(feature = "typescript")]
        ["demo"] => swdf::demo::run(false),
        #[cfg(feature = "typescript")]
        ["demo", "--multi"] => swdf::demo::run(true),
        #[cfg(feature = "typescript")]
        ["demo", ..] => bail!("usage: swdf demo [--multi]"),
        ["order"] => {
            let order = swdf::call("parseOrder", &[read_input()?.into()])?;
            ensure!(!order.is_null(), "INVALID_ORDER");
            Ok(order)
        }
        ["gate"] => swdf::assess_snapshot(&read_input()?).map_err(anyhow::Error::msg),
        #[cfg(feature = "typescript")]
        ["execute"] => swdf::runner::execute(&serde_json::from_str(&read_input()?)?),
        #[cfg(feature = "typescript")]
        ["static-check"] => {
            swdf::candidate::static_check::run(&serde_json::from_str(&read_input()?)?)
        }
        _ => bail!(
            "usage: swdf tui [RUN_ID] | swdf [--record] worker ... | swdf gate | order | worker --capabilities | worker --plan FILE [--base BASE [--edits FILE | --verify DIGEST [--write]]] | worker --profile FILE [--apply BASE] | worker --self | inspect-merge BASE HEAD MERGE{}",
            if cfg!(feature = "typescript") {
                " | worker --local | demo [--multi] | execute | static-check"
            } else {
                ""
            }
        ),
    }?;
    println!("{value}");
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
