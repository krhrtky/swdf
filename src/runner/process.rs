use anyhow::{Context, Result, ensure};
use std::{
    io::{Read, Seek, Write},
    process::{Command, Output, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

pub fn subprocess(
    command: &mut Command,
    input: Option<&[u8]>,
    timeout_seconds: u64,
    max_output_bytes: u64,
) -> Result<Output> {
    // Anonymous files keep large requests and both output streams from blocking one another.
    let stdin = match input {
        Some(data) => {
            let mut f = tempfile::tempfile()?;
            f.write_all(data)?;
            f.rewind()?;
            Stdio::from(f)
        }
        None => Stdio::null(),
    };
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let started = Instant::now();
    let mut child = command
        .stdin(stdin)
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .context("EXECUTION")?;
    let mut wait = || -> Result<_> {
        loop {
            ensure!(
                started.elapsed() < Duration::from_secs(timeout_seconds),
                "TIMEOUT"
            );
            ensure!(
                stdout.metadata()?.len() <= max_output_bytes
                    && stderr.metadata()?.len() <= max_output_bytes,
                "OUTPUT"
            );
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            sleep(Duration::from_millis(2));
        }
    };
    let status = match wait() {
        Ok(status) => status,
        Err(error) => {
            let _ = child.kill();
            child.wait().context("STOP_UNKNOWN")?;
            return Err(error);
        }
    };
    let read = |f: &mut std::fs::File| -> Result<Vec<u8>> {
        f.rewind()?;
        let mut bytes = Vec::new();
        f.take(max_output_bytes + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= max_output_bytes, "OUTPUT");
        Ok(bytes)
    };
    Ok(Output {
        status,
        stdout: read(&mut stdout)?,
        stderr: read(&mut stderr)?,
    })
}
