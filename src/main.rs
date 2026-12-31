use anyhow::{Context, Result, bail};
use serde_json::json;
use std::{env, fs, path::Path, process::ExitCode};
use swdf::{contract, discovery, local, pager};

const USAGE: &str = "swdf demo DIR | input DIR | run DIR ANSWER.json... | inspect DIR | reconcile DIR | observe DIR VIEWS INVALID FORWARD_BOOL | verify EXPR | answers | scan DIR CONFIG | watch DIR CONFIG [COUNT] | patrol-status DIR | monitor DIR";

fn main() -> Result<ExitCode> {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.as_slice() {
        [op] if op == "--help" || op == "-h" => {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        [op, dir, config] if op == "scan" => discovery::scan(Path::new(dir), Path::new(config))?,
        [op, dir, config, rest @ ..] if op == "watch" && rest.len() <= 1 => {
            let count = rest.first().map(|s| s.parse()).transpose()?;
            let ok = discovery::watch(Path::new(dir), Path::new(config), count)?;
            return Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        [op, dir] if op == "patrol-status" => discovery::status(Path::new(dir))?,
        [op, dir] if op == "monitor" => {
            let ok = discovery::monitor(Path::new(dir))?;
            return Ok(if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            });
        }
        [op, dir] if op == "inspect" => local::inspect(Path::new(dir))?,
        [op, dir] if op == "demo" => local::run(Path::new(dir), &local::demo_answers())?,
        [op, dir, files @ ..] if op == "run" && (1..=3).contains(&files.len()) => {
            let answers = files
                .iter()
                .map(|f| contract::parse(&fs::read(f).with_context(|| f.clone())?))
                .collect::<Result<Vec<_>>>()?;
            local::run(Path::new(dir), &answers)?
        }
        [op, dir] if op == "input" => {
            use std::io::Write;
            std::io::stdout().write_all(&local::next_input(Path::new(dir))?)?;
            return Ok(ExitCode::SUCCESS);
        }
        [op, dir] if op == "reconcile" => local::reconcile(Path::new(dir))?,
        [op, dir, views, invalid, forward] if op == "observe" => local::follow_up(
            Path::new(dir),
            views.parse()?,
            invalid.parse()?,
            forward.parse()?,
        )?,
        [op, expression] if op == "verify" => {
            let report = pager::verify(expression)?;
            json!({"passed":report.passed(),"repairable":report.repairable(),"report":report})
        }
        [op] if op == "answers" => json!(local::demo_answers()),
        _ => bail!("{USAGE}"),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    if result["status"] == "RUNNING" {
        return Ok(ExitCode::from(2));
    }
    if result["passed"] == false || !result["reason"].is_null() {
        return Ok(ExitCode::FAILURE);
    }
    Ok(match result["phase"].as_str() {
        None | Some("MERGED") => ExitCode::SUCCESS,
        Some("UNKNOWN") => ExitCode::from(3),
        Some("HELD" | "INCIDENT") => ExitCode::FAILURE,
        Some(_) => ExitCode::from(2),
    })
}
