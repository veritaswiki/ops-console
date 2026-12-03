use chrono::{DateTime, Utc};
use ops_core::config::OpsConfig;
use ops_core::model::{
    AlertCategory, AlertItem, ExposureKind, FleetNodeSnapshot, KeepaliveReport,
    NetworkExposureReport, NodeSource, ServicesReport, Severity, StorageReport,
};

pub fn evaluate_alerts(
    cfg: &OpsConfig,
    services: &ServicesReport,
    network: &NetworkExposureReport,
    keepalive: &KeepaliveReport,
    storage: &StorageReport,
    fleet: &[FleetNodeSnapshot],
    now: DateTime<Utc>,
) -> Vec<AlertItem> {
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

pub fn rollup_severity(alerts: &[AlertItem]) -> Severity {
    if alerts.iter().any(|a| a.severity == Severity::Critical) {
        Severity::Critical
    } else if alerts.iter().any(|a| a.severity == Severity::Warn) {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ops_core::model::ExposureEntry;

    fn empty_reports() -> (
        ServicesReport,
        NetworkExposureReport,
        KeepaliveReport,
        StorageReport,
    ) {
        (
            ServicesReport {
                failed_system_units: vec![],
                failed_user_units: vec![],
                services: vec![],
            },
            NetworkExposureReport {
                tailscale_online: true,
                tailscale_self_ip: Some("100.64.0.1".into()),
                peers: vec![],
                exposures: vec![],
                mihomo_version: None,
                mihomo_proxy_ok: None,
            },
            KeepaliveReport {
                enabled: false,
                remote_host: None,
                remote_service: None,
                remote_active: false,
                status_text: "disabled".into(),
                recent_triggers: 0,
                local_steal_pct: 0.0,
                throttled_suspected: false,
                last_spin_probe: None,
            },
            StorageReport {
                mounts: vec![],
                docker: None,
                candidates: vec![],
                backup_freshness_hours: None,
            },
        )
    }

    #[test]
    fn funnel_signal_keeps_overall_ok_while_inventory_nodes_do_not_page() {
        let cfg = OpsConfig::default();
        let (services, mut network, keepalive, mut storage) = empty_reports();
        network.exposures.push(ExposureEntry {
            port: 10000,
            exposure: ExposureKind::FunnelPublic,
            target: "http://127.0.0.1:18080".into(),
            protocol: "https".into(),
            note: "funnel".into(),
        });
        // Exact threshold must NOT warn; exceeding threshold must warn.
        storage.backup_freshness_hours = Some(cfg.storage.backup_max_age_hours);

        let now = Utc::now();
        let fleet = vec![FleetNodeSnapshot {
            id: "retired-1".into(),
            display_name: "Retired".into(),
            role: "archive".into(),
            ip: "198.51.100.20".into(),
            tailscale_ip: None,
            source: NodeSource::Inventory,
            reachable: false,
            cpu_cores: None,
            mem_used_mib: None,
            mem_total_mib: None,
            mem_avail_mib: None,
            disk_used_pct: None,
            disk_avail_gib: None,
            load_1m: None,
            uptime_text: None,
            services: vec![],
            last_seen: now,
            error: Some("unmanaged".into()),
        }];

        let alerts = evaluate_alerts(&cfg, &services, &network, &keepalive, &storage, &fleet, now);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].id, "funnel-10000");
        assert_eq!(rollup_severity(&alerts), Severity::Ok);

        storage.backup_freshness_hours = Some(cfg.storage.backup_max_age_hours + 0.1);
        let stale_alerts =
            evaluate_alerts(&cfg, &services, &network, &keepalive, &storage, &fleet, now);
        assert!(stale_alerts.iter().any(|a| a.id == "backup-stale"));
        assert_eq!(rollup_severity(&stale_alerts), Severity::Warn);
    }

    #[test]
    fn enabled_inactive_keepalive_escalates_to_critical() {
        let cfg = OpsConfig::default();
        let (services, network, mut keepalive, storage) = empty_reports();
        keepalive.enabled = true;
        keepalive.remote_active = false;
        keepalive.status_text = "inactive".into();

        let alerts = evaluate_alerts(
            &cfg,
            &services,
            &network,
            &keepalive,
            &storage,
            &[],
            Utc::now(),
        );
        assert!(alerts.iter().any(|a| a.id == "keepalive-down"));
        assert_eq!(rollup_severity(&alerts), Severity::Critical);
    }
}
