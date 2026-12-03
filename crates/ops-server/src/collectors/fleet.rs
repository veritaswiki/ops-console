use crate::exec::run_cmd;
use chrono::{Duration, Utc};
use futures_util::future::join_all;
use ops_core::config::{FleetConfig, FleetNodeConfig};
use ops_core::model::{FleetNodeSnapshot, ProbeHeartbeat};
use std::collections::HashMap;

/// Collects fleet status by preferring fresh `ops-probe` heartbeats (< 5 min old)
/// and falling back to concurrent, read-only SSH probes for managed inventory nodes.
pub async fn collect_fleet(
    cfg: &FleetConfig,
    heartbeats: &HashMap<String, ProbeHeartbeat>,
) -> Vec<FleetNodeSnapshot> {
    let now = Utc::now();
    let stale_cutoff = now - Duration::minutes(5);
    let mut results = Vec::new();
    let mut ssh_targets = Vec::new();

    for node in &cfg.nodes {
        if let Some(hb) = heartbeats.get(&node.id)
            && hb.timestamp >= stale_cutoff
        {
            results.push(FleetNodeSnapshot {
                id: node.id.clone(),
                display_name: node.display_name.clone(),
                role: node.role.clone(),
                ip: node.ip.clone(),
                tailscale_ip: node.tailscale_ip.clone(),
                source: "probe".to_string(),
                reachable: true,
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
                error: None,
            });
            continue;
        }

        if !node.managed {
            results.push(FleetNodeSnapshot {
                id: node.id.clone(),
                display_name: node.display_name.clone(),
                role: node.role.clone(),
                ip: node.ip.clone(),
                tailscale_ip: node.tailscale_ip.clone(),
                source: "inventory".to_string(),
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
                error: Some("unmanaged / degraded in inventory".to_string()),
            });
            continue;
        }

        ssh_targets.push(node.clone());
    }

    // Include probe-only nodes not listed in inventory.yaml
    for (id, hb) in heartbeats {
        if !cfg.nodes.iter().any(|n| &n.id == id) {
            results.push(FleetNodeSnapshot {
                id: id.clone(),
                display_name: hb.hostname.clone(),
                role: "probe".to_string(),
                ip: "via-probe".to_string(),
                tailscale_ip: None,
                source: "probe".to_string(),
                reachable: hb.timestamp >= stale_cutoff,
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
                error: if hb.timestamp < stale_cutoff {
                    Some("probe heartbeat stale".to_string())
                } else {
                    None
                },
            });
        }
    }

    let ssh_futs = ssh_targets
        .into_iter()
        .map(|node| probe_node_via_ssh(node, cfg.ssh_key.clone(), cfg.ssh_timeout_secs));
    results.extend(join_all(ssh_futs).await);
    results.sort_by(|a, b| a.id.cmp(&b.id));
    results
}

async fn probe_node_via_ssh(
    node: FleetNodeConfig,
    ssh_key: Option<std::path::PathBuf>,
    timeout_secs: u64,
) -> FleetNodeSnapshot {
    let host_addr = node.tailscale_ip.as_deref().unwrap_or(&node.ip);
    let target = format!("{}@{}", node.ssh_user, host_addr);
    let port_str = node.ssh_port.to_string();
    let timeout_opt = format!("ConnectTimeout={}", timeout_secs.clamp(2, 10));

    let mut args = vec![
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-o",
        timeout_opt.as_str(),
        "-p",
        port_str.as_str(),
    ];
    let key_str = ssh_key.map(|p| p.to_string_lossy().into_owned());
    if let Some(ref k) = key_str {
        args.push("-i");
        args.push(k.as_str());
    }
    args.push(target.as_str());

    let probe_cmd = concat!(
        "c=$(nproc 2>/dev/null || echo 1); ",
        "m=$(free -m | awk '/^Mem:/{printf \"%s|%s|%s\", $3, $2, $7}'); ",
        "d=$(df -PB1 / | awk 'NR==2{gsub(\"%\",\"\",$5); printf \"%s|%.1f\", $5, $4/1073741824}'); ",
        "l=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo 0); ",
        "u=$(awk '{printf \"%d\", $1}' /proc/uptime 2>/dev/null || echo 0); ",
        "s=$(systemctl list-units --type=service --state=running --no-pager --no-legend 2>/dev/null ",
        "| awk '{print $1}' | grep -vE '^(systemd-|dbus|ssh|cron|rsyslog|getty|serial-getty|user@|polkit|networkd|resolved|snapd|unattended|irqbalance|acpid|atd|cloud-|chrony|ntp|ufw|fail2ban|apparmor|auditd|multipathd|qemu-guest|containerd|docker|tailscaled|tat_agent|qcloud|barad|sgagent|ydservice|hostguard|volc|fwupd|upower)' ",
        "| sed 's/\\.service$//' | head -n 12 | tr '\\n' ','); ",
        "printf '%s|%s|%s|%s|%s|%s\\n' \"$c\" \"$m\" \"$d\" \"$l\" \"$u\" \"$s\""
    );
    args.push(probe_cmd);

    let now = Utc::now();
    match run_cmd("ssh", &args, None, timeout_secs + 3).await {
        Ok(out) if out.status_code == 0 => {
            let cols: Vec<&str> = out.stdout.trim().split('|').collect();
            if cols.len() >= 9 {
                let services = cols[8]
                    .split(',')
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .collect();
                return FleetNodeSnapshot {
                    id: node.id,
                    display_name: node.display_name,
                    role: node.role,
                    ip: node.ip,
                    tailscale_ip: node.tailscale_ip,
                    source: "ssh".to_string(),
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
                };
            }
            FleetNodeSnapshot {
                id: node.id,
                display_name: node.display_name,
                role: node.role,
                ip: node.ip,
                tailscale_ip: node.tailscale_ip,
                source: "ssh".to_string(),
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
                error: Some("unexpected SSH probe output".to_string()),
            }
        }
        Ok(out) => FleetNodeSnapshot {
            id: node.id,
            display_name: node.display_name,
            role: node.role,
            ip: node.ip,
            tailscale_ip: node.tailscale_ip,
            source: "ssh".to_string(),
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
            error: Some(
                out.stderr
                    .lines()
                    .next()
                    .unwrap_or("ssh failed")
                    .to_string(),
            ),
        },
        Err(err) => FleetNodeSnapshot {
            id: node.id,
            display_name: node.display_name,
            role: node.role,
            ip: node.ip,
            tailscale_ip: node.tailscale_ip,
            source: "ssh".to_string(),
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
            error: Some(err.to_string()),
        },
    }
}

fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    if days > 0 {
        format!("{days}d {hours}h")
    } else {
        let mins = (secs % 3600) / 60;
        format!("{hours}h {mins}m")
    }
}
