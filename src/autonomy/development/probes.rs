use crate::{
    runner::subprocess_as,
    watch::{Program, Role},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    os::unix::ffi::OsStringExt,
    path::Path,
    process::{Command, Output},
};

fn rejected(output: &Output, reason: &str) -> bool {
    output.status.code() == Some(1)
        && output.stdout.is_empty()
        && output.stderr == reason.as_bytes()
}

pub(super) fn measure(binary: &Path) -> Result<Value> {
    let binary = binary.canonicalize()?;
    let dir = tempfile::tempdir()?;
    let run = |args: &[OsString], stdin: Option<&[u8]>, role| {
        subprocess_as(
            Command::new(&binary)
                .env_clear()
                .current_dir(dir.path())
                .args(args),
            stdin,
            10,
            64 * 1024,
            Program::Target,
            role,
        )
    };
    let inspect = [
        OsString::from("inspect-merge"),
        "a".repeat(40).into(),
        "b".repeat(40).into(),
        "c".repeat(40).into(),
    ];
    let mut invalid_sha = inspect.clone();
    invalid_sha[1] = "HEAD".into();
    ensure!(
        rejected(&run(&invalid_sha, None, Role::Control)?, "SHA\n"),
        "SHA_CONTROL"
    );
    let mut controls = 1;
    let mut arguments = 0;
    for position in 1..inspect.len() {
        for (offset, byte) in [(0, 0xff), (20, 0x80), (39, 0xc2)] {
            let mut sha = vec![b'd'; 40];
            sha[offset] = byte;
            let mut args = inspect.clone();
            args[position] = OsString::from_vec(sha);
            arguments += usize::from(!rejected(&run(&args, None, Role::Arguments)?, "SHA\n"));
        }
    }

    let snapshot: Value = serde_json::from_str(include_str!("../../../spec/example.json"))?;
    let order = &snapshot["order"];
    let mut input = 0;
    for (name, data, expected, reason) in [
        ("order", order, order.clone(), "INVALID_ORDER\n"),
        ("gate", &snapshot, json!("ALLOW_INTENT"), "FORMAT\n"),
    ] {
        let args = [OsString::from(name)];
        let body = serde_json::to_string(data)?;
        let valid = run(&args, Some(body.as_bytes()), Role::Control)?;
        ensure!(
            valid.status.success()
                && valid.stderr.is_empty()
                && serde_json::from_slice::<Value>(&valid.stdout)? == expected,
            "{name} SUCCESS_CONTROL"
        );
        ensure!(
            rejected(&run(&args, Some(b"{"), Role::Control)?, reason),
            "{name} ERROR_CONTROL"
        );
        controls += 2;
        let field = "\"problem\":\"";
        let inside = body.find(field).context("PROBE_INPUT")? + field.len();
        for (offset, byte) in [(0, 0xff), (inside, 0x80), (body.len(), 0xc2)] {
            let mut invalid = body.as_bytes().to_vec();
            invalid.insert(offset, byte);
            input += usize::from(!rejected(&run(&args, Some(&invalid), Role::Input)?, reason));
        }
    }
    Ok(json!({"arguments":arguments,"input":input,"controls":controls}))
}
