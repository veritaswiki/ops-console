mod api;
mod collectors;
mod store;

use anyhow::Result;
use api::{AppState, build_router};
use chrono::Utc;
use clap::Parser;
use collectors::fleet::collect_fleet;
use collectors::host::collect_host_metrics;
use collectors::keepalive::collect_keepalive;
use collectors::network::collect_network_exposure;
use collectors::services::collect_services;
use collectors::storage::collect_storage;
use ops_core::config::OpsConfig;
use ops_core::model::{
    AlertCategory, AlertItem, ExposureKind, NodeSource, OpsSnapshot, Severity, TimeseriesPoint,
};
use ops_core::telemetry::{CpuSample, read_proc_stat_cpu};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use store::Store;
use tokio::sync::RwLock;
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

async fn build_snapshot(
    state: &Arc<AppState>,
    client: &reqwest::Client,
    prev_cpu: &mut Option<CpuSample>,
) -> OpsSnapshot {
    let (host, next_cpu) = collect_host_metrics(*prev_cpu);
    *prev_cpu = next_cpu;

    let last_spin = state.last_spin.read().await.clone();
    let hbs = state.heartbeats.read().await.clone();

    let empty_ssh_cache = HashMap::new();
    let (services, network, keepalive, storage, (fleet, _)) = tokio::join!(
        collect_services(&state.config.local, client),
        collect_network_exposure(&state.config.local, client),
        collect_keepalive(&state.config.keepalive, host.cpu_steal_pct, last_spin),
        collect_storage(&state.config.storage),
        collect_fleet(&state.config.fleet, &hbs, &empty_ssh_cache, true),
    );

    let alerts = evaluate_alerts(
        &state.config,
        &services,
        &network,
        &keepalive,
        &storage,
        &fleet,
    );

    let overall = if alerts.iter().any(|a| a.severity == Severity::Critical) {
        Severity::Critical
    } else if alerts.iter().any(|a| a.severity == Severity::Warn) {
        Severity::Warn
    } else {
        Severity::Ok
    };

    OpsSnapshot {
        version: env!("CARGO_PKG_VERSION").to_string(),
        read_only: state.config.security.read_only,
        generated_at: Utc::now(),
        overall,
        host,
        services,
        network,
        keepalive,
        storage,
        fleet,
        alerts,
    }
}

fn evaluate_alerts(
    cfg: &OpsConfig,
    services: &ops_core::model::ServicesReport,
    network: &ops_core::model::NetworkExposureReport,
    keepalive: &ops_core::model::KeepaliveReport,
    storage: &ops_core::model::StorageReport,
    fleet: &[ops_core::model::FleetNodeSnapshot],
) -> Vec<AlertItem> {
    let now = Utc::now();
    let mut alerts = Vec::new();

    for u in &services.failed_system_units {
        alerts.push(AlertItem {
            id: format!("failed-sys-{u}"),
            category: AlertCategory::Services,
            severity: Severity::Critical,
            title: format!("Failed system unit: {u}"),
            detail: "Systemd unit is in failed state".into(),
            timestamp: now,
        });
    }
    for u in &services.failed_user_units {
        alerts.push(AlertItem {
            id: format!("failed-usr-{u}"),
            category: AlertCategory::Services,
            severity: Severity::Critical,
            title: format!("Failed user unit: {u}"),
            detail: "Systemd user unit is in failed state".into(),
            timestamp: now,
        });
    }
    for svc in &services.services {
        if !svc.active {
            alerts.push(AlertItem {
                id: format!("svc-down-{}", svc.name),
                category: AlertCategory::Services,
                severity: Severity::Critical,
                title: format!("Service unhealthy: {}", svc.name),
                detail: format!("{} ({})", svc.state, svc.scope.as_str()),
                timestamp: now,
            });
        }
    }
    for m in &storage.mounts {
        if m.severity != Severity::Ok {
            alerts.push(AlertItem {
                id: format!("disk-{}", m.mount),
                category: AlertCategory::Storage,
                severity: m.severity,
                title: format!("Disk pressure on {}: {}%", m.mount, m.used_pct),
                detail: format!("{:.1} GiB available of {:.1} GiB", m.avail_gib, m.total_gib),
                timestamp: now,
            });
        }
    }
    if let Some(age) = storage.backup_freshness_hours
        && age > cfg.storage.backup_max_age_hours
    {
        alerts.push(AlertItem {
            id: "backup-stale".into(),
            category: AlertCategory::Storage,
            severity: Severity::Warn,
            title: format!("Backup stale: {age:.1}h old"),
            detail: format!("Exceeds threshold {:.1}h", cfg.storage.backup_max_age_hours),
            timestamp: now,
        });
    }
    if keepalive.enabled && !keepalive.remote_active {
        alerts.push(AlertItem {
            id: "keepalive-down".into(),
            category: AlertCategory::Keepalive,
            severity: Severity::Critical,
            title: "Remote keepalive / steal-guard inactive".into(),
            detail: keepalive.status_text.clone(),
            timestamp: now,
        });
    }
    if keepalive.throttled_suspected {
        alerts.push(AlertItem {
            id: "cpu-throttle".into(),
            category: AlertCategory::Keepalive,
            severity: Severity::Critical,
            title: format!(
                "CPU throttling suspected (steal {:.1}%)",
                keepalive.local_steal_pct
            ),
            detail: "Check remote keepalive / steal-guard immediately".into(),
            timestamp: now,
        });
    }
    for exp in &network.exposures {
        if exp.exposure == ExposureKind::FunnelPublic {
            alerts.push(AlertItem {
                id: format!("funnel-{}", exp.port),
                category: AlertCategory::Network,
                severity: Severity::Ok,
                title: format!("Public Tailscale Funnel on :{}", exp.port),
                detail: format!("Proxies to {} — verify upstream auth", exp.target),
                timestamp: now,
            });
        }
    }
    for node in fleet {
        if !node.reachable && node.source != NodeSource::Inventory {
            alerts.push(AlertItem {
                id: format!("fleet-down-{}", node.id),
                category: AlertCategory::Fleet,
                severity: Severity::Warn,
                title: format!("Fleet node unreachable: {}", node.id),
                detail: node.error.clone().unwrap_or_else(|| "unreachable".into()),
                timestamp: now,
            });
        }
    }

    alerts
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

    let store = Store::open(&cfg.server.data_dir)?;
    let initial_hbs = store.load_heartbeats().unwrap_or_default();

    let state = Arc::new(AppState {
        config: cfg.clone(),
        store,
        snapshot: RwLock::new(None),
        heartbeats: RwLock::new(initial_hbs),
        last_spin: RwLock::new(None),
    });

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;

    let mut prev_cpu = read_proc_stat_cpu("cpu");
    tokio::time::sleep(Duration::from_millis(250)).await;
    let first_snap = build_snapshot(&state, &client, &mut prev_cpu).await;

    if cli.snapshot_once {
        println!("{}", serde_json::to_string_pretty(&first_snap)?);
        return Ok(());
    }

    *state.snapshot.write().await = Some(first_snap);

    // Background periodic collector
    let bg_state = Arc::clone(&state);
    let bg_client = client.clone();
    let interval = cfg.server.sample_interval_secs.max(10);
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(interval));
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let snap = build_snapshot(&bg_state, &bg_client, &mut prev_cpu).await;
            let mem_pct = if snap.host.mem_total_mib > 0 {
                (snap.host.mem_used_mib as f64 / snap.host.mem_total_mib as f64) * 100.0
            } else {
                0.0
            };
            let root_pct = snap
                .storage
                .mounts
                .iter()
                .find(|m| m.mount == "/")
                .map(|m| m.used_pct)
                .unwrap_or(0);
            let data_pct = snap
                .storage
                .mounts
                .iter()
                .find(|m| m.mount != "/")
                .map(|m| m.used_pct);

            if let Err(err) = bg_state.store.insert_timeseries(&TimeseriesPoint {
                timestamp: snap.generated_at,
                cpu_user_pct: snap.host.cpu_user_pct,
                cpu_steal_pct: snap.host.cpu_steal_pct,
                mem_used_pct: (mem_pct * 10.0).round() / 10.0,
                root_disk_pct: root_pct,
                data_disk_pct: data_pct,
            }) {
                warn!(error = %err, "failed to persist timeseries point");
            }
            *bg_state.snapshot.write().await = Some(snap);
        }
    });

    let addr: SocketAddr = format!("{}:{}", cfg.server.host, cfg.server.port).parse()?;
    let router = build_router(state);
    info!(%addr, read_only = cfg.security.read_only, "ops-console listening");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}
