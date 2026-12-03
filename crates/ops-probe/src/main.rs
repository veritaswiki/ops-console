use anyhow::Result;
use chrono::Utc;
use clap::Parser;
use ops_core::model::ProbeHeartbeat;
use std::time::Duration;
use tokio::process::Command;
use tracing::{info, warn};

/// Lightweight, backoff-safe node telemetry probe for ops-console.
/// Built for micro-RAM VPS nodes (e.g. 512 MiB RAM) with zero runtime dependencies.
#[derive(Parser, Debug)]
#[command(name = "ops-probe", version, about)]
struct Args {
    /// Ops Console server base URL (e.g. http://100.64.0.1:4320)
    #[arg(long, env = "OPS_SERVER_URL")]
    server: String,

    /// Node identifier matching inventory.yaml
    #[arg(long, env = "OPS_NODE_ID")]
    node_id: Option<String>,

    /// Bearer token for probe ingestion
    #[arg(long, env = "OPS_PROBE_TOKEN")]
    token: Option<String>,

    /// Normal push interval in seconds
    #[arg(long, env = "OPS_INTERVAL_SECS", default_value_t = 30)]
    interval_secs: u64,

    /// Maximum exponential backoff in seconds when server is unreachable
    #[arg(long, env = "OPS_MAX_BACKOFF_SECS", default_value_t = 600)]
    max_backoff_secs: u64,

    /// Send one heartbeat and exit (useful for cron/testing)
    #[arg(long, default_value_t = false)]
    once: bool,
}

#[derive(Debug, Clone)]
pub struct BackoffState {
    base_secs: u64,
    max_secs: u64,
    consecutive_failures: u32,
}

impl BackoffState {
    pub fn new(base_secs: u64, max_secs: u64) -> Self {
        Self {
            base_secs: base_secs.max(5),
            max_secs: max_secs.max(base_secs.max(5)),
            consecutive_failures: 0,
        }
    }

    pub fn on_success(&mut self) -> Duration {
        self.consecutive_failures = 0;
        Duration::from_secs(self.base_secs)
    }

    /// Exponential backoff capped at max_secs to prevent reconnect storms
    /// when the control plane is intentionally stopped.
    pub fn on_failure(&mut self) -> Duration {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        let shift = (self.consecutive_failures - 1).min(10);
        let delay = self.base_secs.saturating_mul(1u64 << shift).min(self.max_secs);
        Duration::from_secs(delay)
    }
}

async fn collect_heartbeat(node_id: &str) -> ProbeHeartbeat {
    let hostname = std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| node_id.to_string());

    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let (mem_total_mib, mem_avail_mib) = parse_meminfo();
    let mem_used_mib = mem_total_mib.saturating_sub(mem_avail_mib);
    let load_1m = parse_load_1m();
    let uptime_secs = parse_uptime_secs();
    let (disk_used_pct, disk_avail_gib) = collect_root_disk().await;
    let services = collect_running_services().await;

    ProbeHeartbeat {
        node_id: node_id.to_string(),
        hostname,
        cpu_cores,
        mem_used_mib,
        mem_total_mib,
        mem_avail_mib,
        disk_used_pct,
        disk_avail_gib,
        load_1m,
        uptime_secs,
        services,
        timestamp: Utc::now(),
    }
}

fn parse_meminfo() -> (u64, u64) {
    let raw = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    (total_kb / 1024, avail_kb / 1024)
}

fn parse_load_1m() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0)
}

fn parse_uptime_secs() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|f| f as u64)
        .unwrap_or(0)
}

async fn collect_root_disk() -> (u8, f64) {
    let out = Command::new("df").args(["-PB1", "/"]).output().await;
    let Ok(out) = out else {
        return (0, 0.0);
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 5 {
            let avail_b: f64 = cols[3].parse().unwrap_or(0.0);
            let pct: u8 = cols[4].trim_end_matches('%').parse().unwrap_or(0);
            return (pct, (avail_b / 1_073_741_824.0 * 10.0).round() / 10.0);
        }
    }
    (0, 0.0)
}

async fn collect_running_services() -> Vec<String> {
    let out = Command::new("systemctl")
        .args(["list-units", "--type=service", "--state=running", "--no-pager", "--no-legend"])
        .output()
        .await;
    let Ok(out) = out else {
        return vec![];
    };
    let noise = [
        "systemd-", "dbus", "ssh", "cron", "rsyslog", "getty", "serial-getty",
        "user@", "polkit", "networkd", "resolved", "snapd", "unattended",
        "irqbalance", "acpid", "atd", "cloud-", "chrony", "ntp", "ufw",
        "fail2ban", "apparmor", "auditd", "multipathd", "qemu-guest",
        "containerd", "docker", "tailscaled", "tat_agent", "qcloud", "barad",
        "sgagent", "ydservice", "hostguard", "volc", "fwupd", "upower",
    ];
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(|u| u.trim_end_matches(".service"))
        .filter(|name| !noise.iter().any(|p| name.starts_with(p)))
        .map(String::from)
        .take(20)
        .collect()
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();

    let args = Args::parse();
    let node_id = args.node_id.unwrap_or_else(|| {
        std::fs::read_to_string("/etc/hostname")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown-node".to_string())
    });

    let endpoint = format!("{}/api/probe/heartbeat", args.server.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?;

    let mut backoff = BackoffState::new(args.interval_secs, args.max_backoff_secs);
    info!(node_id = %node_id, endpoint = %endpoint, interval = args.interval_secs, max_backoff = args.max_backoff_secs, "ops-probe started");

    loop {
        let hb = collect_heartbeat(&node_id).await;
        let mut req = client.post(&endpoint).json(&hb);
        if let Some(ref tok) = args.token {
            req = req.bearer_auth(tok);
        }

        let wait = match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                if backoff.consecutive_failures > 0 {
                    info!("reconnected to ops-console server");
                }
                backoff.on_success()
            }
            Ok(resp) => {
                let d = backoff.on_failure();
                warn!(status = %resp.status(), failures = backoff.consecutive_failures, next_retry_secs = d.as_secs(), "heartbeat rejected");
                d
            }
            Err(err) => {
                let d = backoff.on_failure();
                warn!(error = %err, failures = backoff.consecutive_failures, next_retry_secs = d.as_secs(), "heartbeat failed, backing off");
                d
            }
        };

        if args.once {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = tokio::signal::ctrl_c() => {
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
        assert_eq!(b.on_failure().as_secs(), 30);
    }
}
