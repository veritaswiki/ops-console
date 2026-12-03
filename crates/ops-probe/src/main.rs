use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::{Parser, Subcommand};
use ops_core::exec::{run_cmd, shutdown_signal};
use ops_core::model::ProbeHeartbeat;
use ops_core::telemetry::{
    parse_df_output, parse_running_services, read_cpu_cores, read_hostname, read_loadavg,
    read_meminfo, read_uptime_secs,
};
use ops_core::update::{
    DEFAULT_GITHUB_API_BASE, DEFAULT_GITHUB_REPO, SelfUpdateRequest, ServiceRestartSpec,
    run_self_update,
};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tracing::{info, warn};

/// Lightweight, backoff-safe node telemetry probe for ops-console.
/// Built for micro-RAM VPS nodes (e.g. 512 MiB RAM) with a single-threaded async runtime.
#[derive(Parser, Debug)]
#[command(name = "ops-probe", version, about)]
struct Args {
    /// Ops Console server base URL (e.g. http://100.64.0.1:4320)
    #[arg(long, env = "OPS_SERVER_URL")]
    server: Option<String>,

    /// Node identifier matching inventory.yaml
    #[arg(long, env = "OPS_NODE_ID")]
    node_id: Option<String>,

    /// Bearer token for probe ingestion
    #[arg(long, env = "OPS_PROBE_TOKEN")]
    token: Option<String>,

    /// Path to file containing Bearer token (avoids exposing secret in argv/env)
    #[arg(long, env = "OPS_PROBE_TOKEN_FILE")]
    token_file: Option<PathBuf>,

    /// Normal push interval in seconds
    #[arg(long, env = "OPS_INTERVAL_SECS", default_value_t = 30)]
    interval_secs: u64,

    /// Maximum exponential backoff in seconds when server is unreachable
    #[arg(long, env = "OPS_MAX_BACKOFF_SECS", default_value_t = 600)]
    max_backoff_secs: u64,

    /// Send one heartbeat and exit (useful for cron/testing)
    #[arg(long, default_value_t = false)]
    once: bool,

    #[command(subcommand)]
    command: Option<ProbeCommand>,
}

#[derive(Subcommand, Debug)]
enum ProbeCommand {
    /// Check or apply formal GitHub Release updates (incremental binary delta with full-binary fallback)
    #[command(disable_version_flag = true)]
    SelfUpdate(SelfUpdateArgs),
}

#[derive(Parser, Debug, Clone)]
struct SelfUpdateArgs {
    /// Check formal release availability without modifying the installed binary
    #[arg(long, default_value_t = false)]
    check: bool,

    /// Pin to a specific formal release version/tag (drafts and pre-releases are rejected)
    #[arg(long, visible_alias = "target-version", conflicts_with = "rollback")]
    version: Option<String>,

    /// Restore the previous `.bak` binary saved before the last self-update
    #[arg(long, default_value_t = false, conflicts_with = "check")]
    rollback: bool,

    /// Override target binary path on disk (defaults to current executable)
    #[arg(long)]
    bin_path: Option<PathBuf>,

    /// Optional systemd unit to restart after atomic binary swap (auto-rolls back if restart fails)
    #[arg(long)]
    restart_service: Option<String>,

    /// Restart the systemd unit in `--user` scope instead of system scope
    #[arg(long, default_value_t = false)]
    user_service: bool,

    /// GitHub `owner/name` repository hosting formal releases
    #[arg(long, env = "OPS_UPDATE_REPO", default_value = DEFAULT_GITHUB_REPO)]
    repo: String,

    /// GitHub REST API base URL
    #[arg(long, env = "OPS_UPDATE_API_BASE", default_value = DEFAULT_GITHUB_API_BASE)]
    api_base: String,

    /// Optional GitHub API token for higher rate limits
    #[arg(long, env = "OPS_GITHUB_TOKEN")]
    github_token: Option<String>,

    /// Print structured JSON outcome to stdout
    #[arg(long, default_value_t = false)]
    json: bool,
}

#[derive(Debug, Clone)]
pub struct BackoffState {
    base_secs: u64,
    max_secs: u64,
    consecutive_failures: u32,
}

impl BackoffState {
    pub fn new(base_secs: u64, max_secs: u64) -> Self {
        let base = base_secs.max(5);
        Self {
            base_secs: base,
            max_secs: max_secs.max(base),
            consecutive_failures: 0,
        }
    }

    pub fn consecutive_failures(&self) -> u32 {
        self.consecutive_failures
    }

    pub fn on_success(&mut self) -> Duration {
        self.consecutive_failures = 0;
        Duration::from_secs(self.base_secs)
    }

    /// Exponential backoff capped at `max_secs` to prevent reconnect storms
    /// when the control plane is intentionally stopped.
    pub fn on_failure(&mut self) -> Duration {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let shift = (self.consecutive_failures - 1).min(10);
        let delay = self
            .base_secs
            .saturating_mul(1u64 << shift)
            .min(self.max_secs);
        Duration::from_secs(delay)
    }
}

fn resolve_probe_token(inline: Option<String>, file: Option<&Path>) -> Result<Option<String>> {
    if let Some(tok) = inline
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Ok(Some(tok));
    }
    let Some(path) = file else {
        return Ok(None);
    };
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read probe token file {}", path.display()))?;
    let trimmed = raw.trim().to_string();
    Ok((!trimmed.is_empty()).then_some(trimmed))
}

async fn collect_heartbeat(node_id: &str) -> ProbeHeartbeat {
    let hostname = read_hostname(node_id);
    let cpu_cores = read_cpu_cores();
    let mem = read_meminfo();
    let (load_1m, _, _) = read_loadavg();
    let uptime_secs = read_uptime_secs();
    let ((disk_used_pct, disk_avail_gib), services) =
        tokio::join!(collect_root_disk(), collect_running_services());

    ProbeHeartbeat {
        node_id: node_id.to_string(),
        hostname,
        cpu_cores,
        mem_used_mib: mem.mem_used_mib,
        mem_total_mib: mem.mem_total_mib,
        mem_avail_mib: mem.mem_available_mib,
        disk_used_pct,
        disk_avail_gib,
        load_1m,
        uptime_secs,
        services,
        timestamp: Utc::now(),
    }
}

async fn collect_root_disk() -> (u8, f64) {
    let Ok(out) = run_cmd("df", &["-PB1", "/"], None, 4).await else {
        return (0, 0.0);
    };
    if out.status_code != 0 {
        return (0, 0.0);
    }
    parse_df_output(&out.stdout)
        .map(|d| (d.used_pct, d.avail_gib))
        .unwrap_or((0, 0.0))
}

async fn collect_running_services() -> Vec<String> {
    let args = [
        "list-units",
        "--type=service",
        "--state=running",
        "--no-pager",
        "--no-legend",
    ];
    let Ok(out) = run_cmd("systemctl", &args, None, 4).await else {
        return vec![];
    };
    if out.status_code != 0 {
        return vec![];
    }
    parse_running_services(&out.stdout)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args = Args::parse();
    if let Some(ProbeCommand::SelfUpdate(cmd)) = args.command {
        let restart_service = cmd
            .restart_service
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(|unit| ServiceRestartSpec {
                unit,
                user_scope: cmd.user_service,
            });
        let github_token = cmd
            .github_token
            .or_else(|| std::env::var("GITHUB_TOKEN").ok());
        let outcome = run_self_update(&SelfUpdateRequest {
            component: "ops-probe".to_string(),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            repo: cmd.repo,
            api_base: cmd.api_base,
            target_version: cmd.version,
            check_only: cmd.check,
            rollback: cmd.rollback,
            bin_path: cmd.bin_path,
            restart_service,
            github_token,
        })
        .await?;
        println!("{}", outcome.format_report("ops-probe", cmd.json)?);
        return Ok(());
    }

    let Some(server) = args
        .server
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    else {
        bail!("missing required --server <URL> or OPS_SERVER_URL environment variable");
    };
    let token = resolve_probe_token(args.token, args.token_file.as_deref())?;
    let node_id = args
        .node_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| read_hostname("unknown-node"));

    let endpoint = format!("{}/api/probe/heartbeat", server.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;

    let mut backoff = BackoffState::new(args.interval_secs, args.max_backoff_secs);
    info!(
        node_id = %node_id,
        endpoint = %endpoint,
        interval = args.interval_secs,
        max_backoff = args.max_backoff_secs,
        "ops-probe started"
    );

    loop {
        let hb = collect_heartbeat(&node_id).await;
        let mut req = client.post(&endpoint).json(&hb);
        if let Some(ref tok) = token {
            req = req.bearer_auth(tok);
        }

        let wait = match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                if backoff.consecutive_failures() > 0 {
                    info!("reconnected to ops-console server");
                }
                backoff.on_success()
            }
            Ok(resp) => {
                let d = backoff.on_failure();
                warn!(
                    status = %resp.status(),
                    failures = backoff.consecutive_failures(),
                    next_retry_secs = d.as_secs(),
                    "heartbeat rejected"
                );
                d
            }
            Err(err) => {
                let d = backoff.on_failure();
                warn!(
                    error = %err.without_url(),
                    failures = backoff.consecutive_failures(),
                    next_retry_secs = d.as_secs(),
                    "heartbeat failed, backing off"
                );
                d
            }
        };

        if args.once {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = shutdown_signal() => {
                info!("ops-probe shutting down");
                break;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exponential_backoff_caps_and_resets() {
        let mut b = BackoffState::new(30, 300);
        assert_eq!(b.on_failure().as_secs(), 30);
        assert_eq!(b.on_failure().as_secs(), 60);
        assert_eq!(b.on_failure().as_secs(), 120);
        assert_eq!(b.on_failure().as_secs(), 240);
        assert_eq!(b.on_failure().as_secs(), 300);
        assert_eq!(b.on_failure().as_secs(), 300);
        assert_eq!(b.on_success().as_secs(), 30);
        assert_eq!(b.consecutive_failures(), 0);
        assert_eq!(b.on_failure().as_secs(), 30);
    }

    #[test]
    fn backoff_clamps_minimum_base_and_inverted_max() {
        let mut b = BackoffState::new(1, 2);
        assert_eq!(b.on_success().as_secs(), 5);
        assert_eq!(b.on_failure().as_secs(), 5);
    }

    #[test]
    fn cli_schema_allows_self_update_without_server_url() {
        use clap::CommandFactory;
        Args::command().debug_assert();

        let parsed = Args::try_parse_from([
            "ops-probe",
            "self-update",
            "--check",
            "--version",
            "v1.1.0",
            "--json",
        ])
        .expect("parse self-update without --server");
        assert!(parsed.server.is_none());
        assert!(matches!(
            parsed.command,
            Some(ProbeCommand::SelfUpdate(SelfUpdateArgs {
                check: true,
                json: true,
                ..
            }))
        ));
    }
}
