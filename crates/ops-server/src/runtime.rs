use crate::alerts::{evaluate_alerts, rollup_severity};
use crate::api::AppState;
use crate::collectors::fleet::collect_fleet;
use crate::collectors::host::collect_host_metrics;
use crate::collectors::keepalive::collect_keepalive;
use crate::collectors::network::collect_network_exposure;
use crate::collectors::services::collect_services;
use crate::collectors::storage::collect_storage;
use chrono::Utc;
use ops_core::model::{FleetNodeSnapshot, OpsSnapshot, TimeseriesPoint};
use ops_core::telemetry::{CpuSample, read_proc_stat_cpu, round1};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::warn;

pub struct SnapshotEngine {
    client: reqwest::Client,
    prev_cpu: Option<CpuSample>,
    ssh_fleet_cache: HashMap<String, FleetNodeSnapshot>,
    last_ssh_poll: Option<Instant>,
}

impl SnapshotEngine {
    pub fn new(client: reqwest::Client) -> Self {
        Self {
            client,
            prev_cpu: read_proc_stat_cpu("cpu"),
            ssh_fleet_cache: HashMap::new(),
            last_ssh_poll: None,
        }
    }

    pub async fn collect_once(&mut self, state: &AppState) -> OpsSnapshot {
        let (host, next_cpu) = collect_host_metrics(self.prev_cpu);
        self.prev_cpu = next_cpu;

        let last_spin = state.last_spin.read().await.clone();
        let hbs = state.heartbeats.read().await.clone();

        let fleet_interval = Duration::from_secs(state.config.server.fleet_poll_interval_secs);
        let allow_ssh_poll = self
            .last_ssh_poll
            .is_none_or(|prev| prev.elapsed() >= fleet_interval);

        let (services, network, keepalive, storage, (fleet, next_ssh_cache)) = tokio::join!(
            collect_services(&state.config.local, &self.client),
            collect_network_exposure(&state.config.local, &self.client),
            collect_keepalive(&state.config.keepalive, host.cpu_steal_pct, last_spin),
            collect_storage(&state.config.storage),
            collect_fleet(
                &state.config.fleet,
                &hbs,
                &self.ssh_fleet_cache,
                allow_ssh_poll,
            ),
        );

        self.ssh_fleet_cache = next_ssh_cache;
        if allow_ssh_poll {
            self.last_ssh_poll = Some(Instant::now());
        }

        let now = Utc::now();
        let alerts = evaluate_alerts(
            &state.config,
            &services,
            &network,
            &keepalive,
            &storage,
            &fleet,
            now,
        );
        let overall = rollup_severity(&alerts);

        OpsSnapshot {
            version: env!("CARGO_PKG_VERSION").to_string(),
            read_only: state.config.security.read_only,
            generated_at: now,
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

    pub fn spawn_periodic(mut self, state: Arc<AppState>) {
        let interval_secs = state.config.server.sample_interval_secs.max(10);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
            ticker.tick().await;
            loop {
                ticker.tick().await;
                let snap = self.collect_once(&state).await;
                let point = snapshot_to_timeseries(&snap);
                if let Err(err) = state.store.insert_timeseries(&point) {
                    warn!(error = %err, "failed to persist timeseries point");
                }
                *state.snapshot.write().await = Some(snap);
            }
        });
    }
}

pub fn snapshot_to_timeseries(snap: &OpsSnapshot) -> TimeseriesPoint {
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

    TimeseriesPoint {
        timestamp: snap.generated_at,
        cpu_user_pct: snap.host.cpu_user_pct,
        cpu_steal_pct: snap.host.cpu_steal_pct,
        mem_used_pct: round1(mem_pct),
        root_disk_pct: root_pct,
        data_disk_pct: data_pct,
    }
}
