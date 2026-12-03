mod alerts;
mod api;
mod collectors;
mod runtime;
mod store;

use anyhow::Result;
use api::{AppState, build_router};
use clap::Parser;
use ops_core::config::OpsConfig;
use ops_core::exec::shutdown_signal;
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
