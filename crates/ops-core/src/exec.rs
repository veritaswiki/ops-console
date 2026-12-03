pub use crate::telemetry::validate_ssh_target;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::path::Path;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshHostKeyPolicy {
    Strict,
    AcceptNew,
}

impl SshHostKeyPolicy {
    fn as_ssh_option(self) -> &'static str {
        match self {
            Self::Strict => "StrictHostKeyChecking=yes",
            Self::AcceptNew => "StrictHostKeyChecking=accept-new",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct SshCommandSpec<'a> {
    pub target: &'a str,
    pub port: u16,
    pub identity_file: Option<&'a Path>,
    pub connect_timeout_secs: u64,
    pub total_timeout_secs: u64,
    pub host_key_policy: SshHostKeyPolicy,
    pub remote_command: &'a str,
}

/// Canonical safe command runner: invokes `program` directly with an argument array
/// (never via `sh -c`), closes stdin, kills timed-out children on drop, and enforces
/// a hard wall-clock timeout.
#[allow(clippy::disallowed_methods)]
pub async fn run_cmd(
    program: &str,
    args: &[&str],
    envs: Option<&HashMap<String, String>>,
    timeout_secs: u64,
) -> Result<CmdOutput> {
    if program.is_empty() || program.contains('\0') {
        bail!("invalid program name");
    }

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

    let effective_timeout = Duration::from_secs(timeout_secs.max(1));
    let output = match timeout(effective_timeout, child.wait_with_output()).await {
        Ok(res) => res.with_context(|| format!("failed waiting for {program}"))?,
        Err(_) => bail!("{program} timed out after {}s", effective_timeout.as_secs()),
    };

    Ok(CmdOutput {
        status_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

pub fn build_ssh_args(spec: &SshCommandSpec<'_>) -> Result<Vec<String>> {
    validate_ssh_target(spec.target)?;
    let connect_timeout = spec.connect_timeout_secs.clamp(2, 10);
    let mut args = vec![
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        spec.host_key_policy.as_ssh_option().to_string(),
        "-o".to_string(),
        format!("ConnectTimeout={connect_timeout}"),
        "-p".to_string(),
        spec.port.to_string(),
    ];

    if let Some(key_path) = spec.identity_file {
        let key_str = key_path.to_string_lossy();
        if key_str.is_empty() || key_str.starts_with('-') || key_str.contains('\0') {
            bail!("invalid SSH identity file path");
        }
        args.push("-i".to_string());
        args.push(key_str.into_owned());
    }

    // `--` terminates OpenSSH option parsing before destination & remote command.
    args.push("--".to_string());
    args.push(spec.target.to_string());
    args.push(spec.remote_command.to_string());
    Ok(args)
}

pub async fn run_ssh(spec: &SshCommandSpec<'_>) -> Result<CmdOutput> {
    let owned_args = build_ssh_args(spec)?;
    let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    run_cmd("ssh", &arg_refs, None, spec.total_timeout_secs).await
}

/// Waits for `SIGINT` (Ctrl-C) or `SIGTERM` (systemd service stop).
pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut sigterm) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = sigterm.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_ssh_option_injection_and_places_double_dash() {
        assert!(validate_ssh_target("-oProxyCommand=id").is_err());
        assert!(validate_ssh_target("root@-oProxyCommand=id").is_err());
        assert!(validate_ssh_target("-root@100.64.0.2").is_err());
        assert!(validate_ssh_target("root@100.64.0.2;id").is_err());
        assert!(validate_ssh_target("root@100.64.0.2").is_ok());
        assert!(validate_ssh_target("deploy@[fd7a:115c:a1e0::1]").is_ok());

        let args = build_ssh_args(&SshCommandSpec {
            target: "root@100.64.0.10",
            port: 2222,
            identity_file: Some(Path::new("/home/user/.ssh/id_ed25519")),
            connect_timeout_secs: 5,
            total_timeout_secs: 8,
            host_key_policy: SshHostKeyPolicy::Strict,
            remote_command: "systemctl is-active 'cloud-keepalive'",
        })
        .unwrap();

        let dd_pos = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[dd_pos + 1], "root@100.64.0.10");
        assert_eq!(args[dd_pos + 2], "systemctl is-active 'cloud-keepalive'");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn run_cmd_captures_output_and_enforces_timeout() {
        let out = run_cmd("printf", &["%s-%s", "ops", "ok"], None, 2)
            .await
            .unwrap();
        assert_eq!(out.status_code, 0);
        assert_eq!(out.stdout, "ops-ok");

        let err = run_cmd("sleep", &["5"], None, 1).await.unwrap_err();
        assert!(err.to_string().contains("timed out"));
    }
}
