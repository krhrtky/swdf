use anyhow::{Result, bail, ensure};
use serde_json::Value;
use std::{
    io::{self, Read},
    process::ExitCode,
};

fn run() -> Result<Value> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "demo") {
        ensure!(
            args.len() == 1 || args.len() == 2 && args[1] == "--multi",
            "usage: swdf demo [--multi]"
        );
        return swdf::demo::run(args.len() == 2);
    }
    ensure!(
        args.len() == 1 && matches!(args[0].as_str(), "order" | "gate" | "execute"),
        "usage: swdf gate | order | execute | demo [--multi]"
    );
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    match args[0].as_str() {
        "order" => {
            let order = swdf::call("parseOrder", &[text.into()])?;
            ensure!(!order.is_null(), "INVALID_ORDER");
            Ok(order)
        }
        "gate" => swdf::assess_snapshot(&text).map_err(anyhow::Error::msg),
        "execute" => swdf::runner::execute(&serde_json::from_str(&text)?),
        _ => bail!("COMMAND"),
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
