use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::time::timeout;

#[derive(Debug, Clone)]
pub struct CmdOutput {
    pub status_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Safe command runner: executes a binary directly with argv (never via `sh -c`)
/// and enforces a hard wall-clock timeout.
pub async fn run_cmd(
    program: &str,
    args: &[&str],
    envs: Option<&HashMap<String, String>>,
    timeout_secs: u64,
) -> Result<CmdOutput> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    if let Some(env_map) = envs {
        for (k, v) in env_map {
            cmd.env(k, v);
        }
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("failed to spawn {program}"))?;

    let output = match timeout(Duration::from_secs(timeout_secs), child.wait_with_output()).await {
        Ok(res) => res.with_context(|| format!("failed waiting for {program}"))?,
        Err(_) => bail!("{program} timed out after {timeout_secs}s"),
    };

    Ok(CmdOutput {
        status_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}
