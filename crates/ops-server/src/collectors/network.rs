use crate::exec::run_cmd;
use ops_core::config::LocalConfig;
use ops_core::model::{ExposureEntry, NetworkExposureReport, TailscalePeer};
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

pub async fn collect_network_exposure(
    cfg: &LocalConfig,
    client: &reqwest::Client,
) -> NetworkExposureReport {
    let (ts_status, ts_serve, mihomo_ver) = tokio::join!(
        run_cmd("tailscale", &["status", "--json"], None, 5),
        run_cmd("tailscale", &["serve", "status", "--json"], None, 5),
        probe_mihomo(cfg, client),
    );

    let mut tailscale_online = false;
    let mut tailscale_self_ip = None;
    let mut peers = Vec::new();

    if let Ok(out) = ts_status
        && out.status_code == 0
        && let Ok(v) = serde_json::from_str::<Value>(&out.stdout)
    {
        tailscale_online = v.get("BackendState").and_then(|s| s.as_str()) == Some("Running");
        tailscale_self_ip = v
            .pointer("/Self/TailscaleIPs/0")
            .and_then(|s| s.as_str())
            .map(String::from);

        if let Some(peer_map) = v.get("Peer").and_then(|p| p.as_object()) {
            for (_k, p) in peer_map {
                let hostname = p
                    .get("HostName")
                    .and_then(|s| s.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let ip = p
                    .pointer("/TailscaleIPs/0")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let os = p
                    .get("OS")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let online = p.get("Online").and_then(|b| b.as_bool()).unwrap_or(false);
                let active = p.get("Active").and_then(|b| b.as_bool()).unwrap_or(false);
                let relay = p
                    .get("Relay")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                peers.push(TailscalePeer {
                    hostname,
                    tailscale_ip: ip,
                    os,
                    online,
                    active,
                    relay,
                });
            }
            peers.sort_by(|a, b| b.online.cmp(&a.online).then(a.hostname.cmp(&b.hostname)));
        }
    }

    let mut exposures = Vec::new();
    if let Ok(out) = ts_serve
        && out.status_code == 0
        && let Ok(v) = serde_json::from_str::<Value>(&out.stdout)
    {
        exposures = parse_tailscale_serve_exposures(&v);
    }

    NetworkExposureReport {
        tailscale_online,
        tailscale_self_ip,
        peers,
        exposures,
        mihomo_version: mihomo_ver.as_ref().map(|(v, _)| v.clone()),
        mihomo_proxy_ok: mihomo_ver.map(|(_, ok)| ok),
    }
}

/// Parses `tailscale serve status --json` and explicitly distinguishes
/// `funnel_public` (AllowFunnel=true) from `tailnet_only` so exposure boundaries
/// never drift from live reality.
pub fn parse_tailscale_serve_exposures(v: &Value) -> Vec<ExposureEntry> {
    let mut funnel_hosts = HashSet::new();
    if let Some(af) = v.get("AllowFunnel").and_then(|a| a.as_object()) {
        for (host_port, enabled) in af {
            if enabled.as_bool() == Some(true) {
                funnel_hosts.insert(host_port.clone());
            }
        }
    }

    let mut entries = Vec::new();
    if let Some(web) = v.get("Web").and_then(|w| w.as_object()) {
        for (host_port, cfg) in web {
            let port = host_port
                .rsplit(':')
                .next()
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(443);
            let is_funnel = funnel_hosts.contains(host_port);
            let target = cfg
                .get("Handlers")
                .and_then(|h| h.as_object())
                .and_then(|h| h.values().next())
                .and_then(|h| h.get("Proxy"))
                .and_then(|p| p.as_str())
                .unwrap_or("unknown")
                .to_string();

            entries.push(ExposureEntry {
                port,
                exposure: if is_funnel {
                    "funnel_public".to_string()
                } else {
                    "tailnet_only".to_string()
                },
                target,
                protocol: "https".to_string(),
                note: if is_funnel {
                    "Public Funnel ON — ensure upstream auth".to_string()
                } else {
                    "Tailscale Serve (tailnet only)".to_string()
                },
            });
        }
    }
    entries.sort_by_key(|e| e.port);
    entries
}

async fn probe_mihomo(cfg: &LocalConfig, client: &reqwest::Client) -> Option<(String, bool)> {
    let ctrl = cfg.mihomo_controller.as_deref()?;
    let url = format!("{}/version", ctrl.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .ok()?;
    let v: Value = resp.json().await.ok()?;
    let ver = v
        .get("version")
        .and_then(|s| s.as_str())
        .unwrap_or("unknown")
        .to_string();
    Some((ver, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_funnel_public_from_tailnet_only() {
        let sample = serde_json::json!({
            "Web": {
                "node.example.ts.net:443": {
                    "Handlers": { "/": { "Proxy": "http://127.0.0.1:3773" } }
                },
                "node.example.ts.net:10000": {
                    "Handlers": { "/": { "Proxy": "http://127.0.0.1:18080" } }
                }
            },
            "AllowFunnel": {
                "node.example.ts.net:10000": true
            }
        });
        let entries = parse_tailscale_serve_exposures(&sample);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].port, 443);
        assert_eq!(entries[0].exposure, "tailnet_only");
        assert_eq!(entries[1].port, 10000);
        assert_eq!(entries[1].exposure, "funnel_public");
    }
}
