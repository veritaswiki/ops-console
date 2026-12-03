mod alerts;
mod api;
mod collectors;
mod runtime;
mod store;

use anyhow::Result;
use api::{AppState, build_router};
use clap::{Parser, Subcommand};
use ops_core::config::OpsConfig;
use ops_core::exec::shutdown_signal;
use ops_core::update::{
    DEFAULT_GITHUB_API_BASE, DEFAULT_GITHUB_REPO, ReleasePackInput, SelfUpdateRequest,
    ServiceRestartSpec, pack_release_bundle, run_self_update,
};
use runtime::{SnapshotEngine, snapshot_to_timeseries};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use store::Store;
use tracing::{info, warn};

/// Lightweight, SSOT-driven, read-only-first personal infrastructure control plane.
#[derive(Parser, Debug)]
#[command(name = "ops-console", version, about)]
struct Cli {
    /// Path to YAML config file (optional; defaults to safe loopback read-only)
    #[arg(short, long, env = "OPS_CONFIG")]
    config: Option<PathBuf>,

    /// Override listen host
    #[arg(long, env = "OPS_HOST")]
    host: Option<String>,

    /// Override listen port
    #[arg(long, env = "OPS_PORT")]
    port: Option<u16>,

    /// Print one live JSON snapshot to stdout and exit (CLI mode for AI agents)
    #[arg(long, default_value_t = false)]
    snapshot_once: bool,

    #[command(subcommand)]
    command: Option<ConsoleCommand>,
}

#[derive(Subcommand, Debug)]
enum ConsoleCommand {
    /// Check or apply formal GitHub Release updates (incremental binary delta with full-binary fallback)
    #[command(disable_version_flag = true)]
    SelfUpdate(SelfUpdateArgs),

    /// Package formal release binaries, incremental bsdiff40 deltas, release-manifest.json, and SHA256SUMS
    #[command(disable_version_flag = true)]
    PackRelease(PackReleaseArgs),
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

#[derive(Parser, Debug, Clone)]
struct PackReleaseArgs {
    /// Formal semver release version (e.g. 1.1.0)
    #[arg(long)]
    version: String,

    /// Git release tag (e.g. v1.1.0)
    #[arg(long)]
    tag: String,

    /// Target platform identifier
    #[arg(long, default_value = "linux-x86_64")]
    platform: String,

    /// Output directory for packaged release assets
    #[arg(long)]
    out_dir: PathBuf,

    /// Built ops-console release binary path
    #[arg(long)]
    ops_console_bin: PathBuf,

    /// Built ops-probe release binary path
    #[arg(long)]
    ops_probe_bin: PathBuf,

    /// Previous formal release version (e.g. 1.0.0) for incremental delta generation
    #[arg(long)]
    prev_version: Option<String>,

    /// Previous formal ops-console binary path
    #[arg(long)]
    prev_ops_console_bin: Option<PathBuf>,

    /// Previous formal ops-probe binary path
    #[arg(long)]
    prev_ops_probe_bin: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "ops_console=info".into()),
        )
        .init();

    let cli = Cli::parse();
    if let Some(command) = cli.command {
        match command {
            ConsoleCommand::SelfUpdate(cmd) => {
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
                    component: "ops-console".to_string(),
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
                println!("{}", outcome.format_report("ops-console", cmd.json)?);
                return Ok(());
            }
            ConsoleCommand::PackRelease(args) => {
                let manifest = pack_release_bundle(&ReleasePackInput {
                    version: args.version,
                    tag: args.tag,
                    platform: args.platform,
                    components: vec![
                        (
                            "ops-console".to_string(),
                            args.ops_console_bin,
                            args.prev_ops_console_bin,
                        ),
                        (
                            "ops-probe".to_string(),
                            args.ops_probe_bin,
                            args.prev_ops_probe_bin,
                        ),
                    ],
                    prev_version: args.prev_version,
                    out_dir: args.out_dir,
                })?;
                println!("{}", serde_json::to_string_pretty(&manifest)?);
                return Ok(());
            }
        }
    }

    let mut cfg = OpsConfig::load(cli.config.as_deref())?;
    if let Some(h) = cli.host {
        cfg.server.host = h;
    }
    if let Some(p) = cli.port {
        cfg.server.port = p;
    }
    cfg.normalize_and_validate()?;

    let store = Store::open(&cfg.server.data_dir)?;
    let initial_hbs = store.load_heartbeats().unwrap_or_default();
    let state = AppState::new(cfg.clone(), store, initial_hbs);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;

    let mut engine = SnapshotEngine::new(client);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let first_snap = engine.collect_once(&state).await;

    if cli.snapshot_once {
        println!("{}", serde_json::to_string_pretty(&first_snap)?);
        return Ok(());
    }

    if let Err(err) = state
        .store
        .insert_timeseries(&snapshot_to_timeseries(&first_snap))
    {
        warn!(error = %err, "failed to persist initial timeseries point");
    }
    *state.snapshot.write().await = Some(first_snap);
    engine.spawn_periodic(Arc::clone(&state));

    let addr: SocketAddr = format!("{}:{}", cfg.server.host, cfg.server.port).parse()?;
    let router = build_router(state);
    info!(%addr, read_only = cfg.security.read_only, "ops-console listening");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    info!("ops-console shut down cleanly");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_schema_validates_self_update_and_pack_release() {
        use clap::CommandFactory;
        Cli::command().debug_assert();

        let upd = Cli::try_parse_from([
            "ops-console",
            "self-update",
            "--check",
            "--version",
            "v1.1.0",
            "--user-service",
            "--restart-service",
            "ops-console.service",
        ])
        .expect("parse self-update");
        assert!(matches!(
            upd.command,
            Some(ConsoleCommand::SelfUpdate(SelfUpdateArgs {
                check: true,
                user_service: true,
                ..
            }))
        ));

        let pack = Cli::try_parse_from([
            "ops-console",
            "pack-release",
            "--version",
            "1.1.0",
            "--tag",
            "v1.1.0",
            "--out-dir",
            "dist-release",
            "--ops-console-bin",
            "target/release/ops-console",
            "--ops-probe-bin",
            "target/release/ops-probe",
            "--prev-version",
            "1.0.0",
        ])
        .expect("parse pack-release");
        assert!(matches!(pack.command, Some(ConsoleCommand::PackRelease(_))));
    }
}
