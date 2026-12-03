use chrono::{DateTime, Duration, Utc};
use futures_util::future::join_all;
use ops_core::config::{FleetConfig, FleetNodeConfig};
use ops_core::exec::{SshCommandSpec, SshHostKeyPolicy, run_ssh};
use ops_core::model::{FleetNodeSnapshot, NodeSource, ProbeHeartbeat};
use ops_core::telemetry::{extract_business_services, format_uptime};
use std::collections::HashMap;
use std::path::PathBuf;

const PROBE_STALE_MINUTES: i64 = 5;
const SSH_MAX_SERVICES: usize = 12;

/// Collects fleet status by preferring fresh `ops-probe` heartbeats (< 5 min old),
/// reusing cached SSH snapshots when `allow_ssh_poll` is false, and falling back to
/// concurrent read-only SSH probes for managed inventory nodes when due.
pub async fn collect_fleet(
    cfg: &FleetConfig,
    heartbeats: &HashMap<String, ProbeHeartbeat>,
    cached_ssh: &HashMap<String, FleetNodeSnapshot>,
    allow_ssh_poll: bool,
) -> (Vec<FleetNodeSnapshot>, HashMap<String, FleetNodeSnapshot>) {
    let now = Utc::now();
    let stale_cutoff = now - Duration::minutes(PROBE_STALE_MINUTES);
    let mut results = Vec::new();
    let mut ssh_targets = Vec::new();
    let mut updated_ssh_cache = cached_ssh.clone();

    for node in &cfg.nodes {
        if let Some(hb) = heartbeats.get(&node.id)
            && hb.timestamp >= stale_cutoff
        {
            results.push(snapshot_from_heartbeat(
                node.id.clone(),
                node.display_name.clone(),
                node.role.clone(),
                node.ip.clone(),
                node.tailscale_ip.clone(),
                hb,
                true,
                None,
            ));
            continue;
        }

        if !node.managed {
            results.push(offline_snapshot(
                node,
                NodeSource::Inventory,
                now,
                "unmanaged / degraded in inventory",
            ));
            continue;
        }

        if !allow_ssh_poll && let Some(cached) = cached_ssh.get(&node.id) {
            results.push(cached.clone());
            continue;
        }

        ssh_targets.push(node.clone());
    }

    // Include probe-only nodes not listed in inventory.yaml
    for (id, hb) in heartbeats {
        if !cfg.nodes.iter().any(|n| &n.id == id) {
            let fresh = hb.timestamp >= stale_cutoff;
            results.push(snapshot_from_heartbeat(
                id.clone(),
                hb.hostname.clone(),
                "probe".to_string(),
                "via-probe".to_string(),
                None,
                hb,
                fresh,
                (!fresh).then(|| "probe heartbeat stale".to_string()),
            ));
        }
    }

    if !ssh_targets.is_empty() {
        let host_key_policy = cfg.strict_host_key_checking;
        let ssh_futs = ssh_targets.into_iter().map(|node| {
            probe_node_via_ssh(
                node,
                cfg.ssh_key.clone(),
                cfg.ssh_timeout_secs,
                host_key_policy,
            )
        });
        for snap in join_all(ssh_futs).await {
            updated_ssh_cache.insert(snap.id.clone(), snap.clone());
            results.push(snap);
        }
    }

    results.sort_by(|a, b| a.id.cmp(&b.id));
    (results, updated_ssh_cache)
}

#[allow(clippy::too_many_arguments)]
fn snapshot_from_heartbeat(
    id: String,
    display_name: String,
    role: String,
    ip: String,
    tailscale_ip: Option<String>,
    hb: &ProbeHeartbeat,
    reachable: bool,
    error: Option<String>,
) -> FleetNodeSnapshot {
    FleetNodeSnapshot {
        id,
        display_name,
        role,
        ip,
        tailscale_ip,
        source: NodeSource::Probe,
        reachable,
        cpu_cores: Some(hb.cpu_cores),
        mem_used_mib: Some(hb.mem_used_mib),
        mem_total_mib: Some(hb.mem_total_mib),
        mem_avail_mib: Some(hb.mem_avail_mib),
        disk_used_pct: Some(hb.disk_used_pct),
        disk_avail_gib: Some(hb.disk_avail_gib),
        load_1m: Some(hb.load_1m),
        uptime_text: Some(format_uptime(hb.uptime_secs)),
        services: hb.services.clone(),
        last_seen: hb.timestamp,
        error,
    }
}

fn offline_snapshot(
    node: &FleetNodeConfig,
    source: NodeSource,
    now: DateTime<Utc>,
    reason: impl Into<String>,
) -> FleetNodeSnapshot {
    FleetNodeSnapshot {
        id: node.id.clone(),
        display_name: node.display_name.clone(),
        role: node.role.clone(),
        ip: node.ip.clone(),
        tailscale_ip: node.tailscale_ip.clone(),
        source,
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
        error: Some(reason.into()),
    }
}

fn parse_ssh_probe_stdout(
    node: &FleetNodeConfig,
    stdout: &str,
    now: DateTime<Utc>,
) -> Option<FleetNodeSnapshot> {
    let cols: Vec<&str> = stdout.trim().split('|').collect();
    if cols.len() < 9 {
        return None;
    }
    let services = extract_business_services(
        cols[8].split(',').map(str::trim).filter(|s| !s.is_empty()),
        SSH_MAX_SERVICES,
    );
    Some(FleetNodeSnapshot {
        id: node.id.clone(),
        display_name: node.display_name.clone(),
        role: node.role.clone(),
        ip: node.ip.clone(),
        tailscale_ip: node.tailscale_ip.clone(),
        source: NodeSource::Ssh,
        reachable: true,
        cpu_cores: cols[0].parse().ok(),
        mem_used_mib: cols[1].parse().ok(),
        mem_total_mib: cols[2].parse().ok(),
        mem_avail_mib: cols[3].parse().ok(),
        disk_used_pct: cols[4].parse().ok(),
        disk_avail_gib: cols[5].parse().ok(),
        load_1m: cols[6].parse().ok(),
        uptime_text: cols[7].parse::<u64>().ok().map(format_uptime),
        services,
        last_seen: now,
        error: None,
    })
}

async fn probe_node_via_ssh(
    node: FleetNodeConfig,
    ssh_key: Option<PathBuf>,
    timeout_secs: u64,
    host_key_policy: SshHostKeyPolicy,
) -> FleetNodeSnapshot {
    let host_addr = node.tailscale_ip.as_deref().unwrap_or(&node.ip);
    let target = format!("{}@{}", node.ssh_user, host_addr);
    let probe_cmd = concat!(
        "c=$(nproc 2>/dev/null || echo 1); ",
        "m=$(free -m | awk '/^Mem:/{printf \"%s|%s|%s\", $3, $2, $7}'); ",
        "d=$(df -PB1 / | awk 'NR==2{gsub(\"%\",\"\",$5); printf \"%s|%.1f\", $5, $4/1073741824}'); ",
        "l=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo 0); ",
        "u=$(awk '{printf \"%d\", $1}' /proc/uptime 2>/dev/null || echo 0); ",
        "s=$(systemctl list-units --type=service --state=running --no-pager --no-legend 2>/dev/null ",
        "| awk '{print $1}' | head -n 128 | tr '\\n' ','); ",
        "printf '%s|%s|%s|%s|%s|%s\\n' \"$c\" \"$m\" \"$d\" \"$l\" \"$u\" \"$s\""
    );

    let now = Utc::now();
    let spec = SshCommandSpec {
        target: &target,
        port: node.ssh_port,
        identity_file: ssh_key.as_deref(),
        connect_timeout_secs: timeout_secs,
        total_timeout_secs: timeout_secs.saturating_add(3),
        host_key_policy,
        remote_command: probe_cmd,
    };

    match run_ssh(&spec).await {
        Ok(out) if out.status_code == 0 => parse_ssh_probe_stdout(&node, &out.stdout, now)
            .unwrap_or_else(|| {
                offline_snapshot(&node, NodeSource::Ssh, now, "unexpected SSH probe output")
            }),
        Ok(out) => offline_snapshot(
            &node,
            NodeSource::Ssh,
            now,
            out.stderr.lines().next().unwrap_or("ssh failed"),
        ),
        Err(err) => offline_snapshot(&node, NodeSource::Ssh, now, err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ssh_probe_line_and_filters_system_noise_canonically() {
        let node = FleetNodeConfig {
            id: "edge-1".into(),
            display_name: "Edge 1".into(),
            ip: "198.51.100.10".into(),
            tailscale_ip: Some("100.64.0.10".into()),
            ssh_port: 22,
            ssh_user: "root".into(),
            role: "relay".into(),
            managed: true,
        };
        let line = "2|190|458|268|52|4.5|0.12|90061|systemd-journald.service,tailscaled.service,sing-box.service,caddy.service,";
        let snap = parse_ssh_probe_stdout(&node, line, Utc::now()).unwrap();
        assert!(snap.reachable);
        assert_eq!(snap.source, NodeSource::Ssh);
        assert_eq!(snap.cpu_cores, Some(2));
        assert_eq!(snap.mem_avail_mib, Some(268));
        assert_eq!(snap.uptime_text.as_deref(), Some("1d 1h"));
        assert_eq!(snap.services, vec!["sing-box", "caddy"]);
    }

    #[tokio::test]
    async fn reuses_cached_ssh_between_polls_while_preferring_fresh_heartbeats() {
        let now = Utc::now();
        let cfg = FleetConfig {
            inventory_path: None,
            ssh_key: None,
            ssh_timeout_secs: 5,
            strict_host_key_checking: SshHostKeyPolicy::AcceptNew,
            nodes: vec![
                FleetNodeConfig {
                    id: "ssh-cached".into(),
                    display_name: "SSH Cached".into(),
                    ip: "198.51.100.10".into(),
                    tailscale_ip: None,
                    ssh_port: 22,
                    ssh_user: "root".into(),
                    role: "edge".into(),
                    managed: true,
                },
                FleetNodeConfig {
                    id: "probe-live".into(),
                    display_name: "Probe Live".into(),
                    ip: "198.51.100.11".into(),
                    tailscale_ip: None,
                    ssh_port: 22,
                    ssh_user: "root".into(),
                    role: "relay".into(),
                    managed: true,
                },
            ],
        };

        let mut cached_ssh = HashMap::new();
        cached_ssh.insert(
            "ssh-cached".into(),
            FleetNodeSnapshot {
                id: "ssh-cached".into(),
                display_name: "SSH Cached".into(),
                role: "edge".into(),
                ip: "198.51.100.10".into(),
                tailscale_ip: None,
                source: NodeSource::Ssh,
                reachable: true,
                cpu_cores: Some(2),
                mem_used_mib: Some(200),
                mem_total_mib: Some(1024),
                mem_avail_mib: Some(824),
                disk_used_pct: Some(40),
                disk_avail_gib: Some(12.0),
                load_1m: Some(0.1),
                uptime_text: Some("2d 0h".into()),
                services: vec!["nginx".into()],
                last_seen: now,
                error: None,
            },
        );

        let mut heartbeats = HashMap::new();
        heartbeats.insert(
            "probe-live".into(),
            ProbeHeartbeat {
                node_id: "probe-live".into(),
                hostname: "probe-live".into(),
                cpu_cores: 1,
                mem_used_mib: 150,
                mem_total_mib: 512,
                mem_avail_mib: 362,
                disk_used_pct: 30,
                disk_avail_gib: 8.5,
                load_1m: 0.02,
                uptime_secs: 7200,
                services: vec!["sing-box".into()],
                timestamp: now,
            },
        );

        let (snaps, _) = collect_fleet(&cfg, &heartbeats, &cached_ssh, false).await;
        assert_eq!(snaps.len(), 2);
        assert_eq!(snaps[0].id, "probe-live");
        assert_eq!(snaps[0].source, NodeSource::Probe);
        assert!(snaps[0].reachable);
        assert_eq!(snaps[1].id, "ssh-cached");
        assert_eq!(snaps[1].source, NodeSource::Ssh);
        assert!(snaps[1].reachable);
    }
}
