use ops_core::config::LocalConfig;
use ops_core::exec::run_cmd;
use ops_core::model::{ExposureEntry, ExposureKind, NetworkExposureReport, TailscalePeer};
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

    let (tailscale_online, tailscale_self_ip, peers) = match ts_status {
        Ok(out) if out.status_code == 0 => serde_json::from_str::<Value>(&out.stdout)
            .ok()
            .map(|v| parse_tailscale_status(&v))
            .unwrap_or((false, None, Vec::new())),
        _ => (false, None, Vec::new()),
    };

    let exposures = match ts_serve {
        Ok(out) if out.status_code == 0 => serde_json::from_str::<Value>(&out.stdout)
            .ok()
            .map(|v| parse_tailscale_serve_exposures(&v))
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    NetworkExposureReport {
        tailscale_online,
        tailscale_self_ip,
        peers,
        exposures,
        mihomo_version: mihomo_ver.as_ref().map(|(v, _)| v.clone()),
        mihomo_proxy_ok: mihomo_ver.map(|(_, ok)| ok),
    }
}

pub fn parse_tailscale_status(v: &Value) -> (bool, Option<String>, Vec<TailscalePeer>) {
    let online = v.get("BackendState").and_then(Value::as_str) == Some("Running");
    let self_ip = v
        .pointer("/Self/TailscaleIPs/0")
        .and_then(Value::as_str)
        .map(String::from);

    let mut peers = Vec::new();
    if let Some(peer_map) = v.get("Peer").and_then(Value::as_object) {
        for p in peer_map.values() {
            peers.push(TailscalePeer {
                hostname: p
                    .get("HostName")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                tailscale_ip: p
                    .pointer("/TailscaleIPs/0")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                os: p
                    .get("OS")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                online: p.get("Online").and_then(Value::as_bool).unwrap_or(false),
                active: p.get("Active").and_then(Value::as_bool).unwrap_or(false),
                relay: p
                    .get("Relay")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            });
        }
        peers.sort_by(|a, b| b.online.cmp(&a.online).then(a.hostname.cmp(&b.hostname)));
    }

    (online, self_ip, peers)
}

/// Parses `tailscale serve status --json` and explicitly distinguishes
/// `funnel_public` (`AllowFunnel=true`) from `tailnet_only` so exposure boundaries
/// never drift from live reality.
pub fn parse_tailscale_serve_exposures(v: &Value) -> Vec<ExposureEntry> {
    let mut funnel_hosts = HashSet::new();
    if let Some(af) = v.get("AllowFunnel").and_then(Value::as_object) {
        for (host_port, enabled) in af {
            if enabled.as_bool() == Some(true) {
                funnel_hosts.insert(host_port.clone());
            }
        }
    }

    let mut entries = Vec::new();
    if let Some(web) = v.get("Web").and_then(Value::as_object) {
        for (host_port, cfg) in web {
            let port = host_port
                .rsplit(':')
                .next()
                .and_then(|p| p.parse::<u16>().ok())
                .unwrap_or(443);
            let is_funnel = funnel_hosts.contains(host_port);
            let target = cfg
                .get("Handlers")
                .and_then(Value::as_object)
                .and_then(|h| h.values().next())
                .and_then(|h| h.get("Proxy"))
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();

            entries.push(ExposureEntry {
                port,
                exposure: if is_funnel {
                    ExposureKind::FunnelPublic
                } else {
                    ExposureKind::TailnetOnly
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
    let ok = resp.status().is_success();
    let v: Value = resp.json().await.ok()?;
    let ver = v
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    Some((ver, ok))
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
        assert_eq!(entries[0].exposure, ExposureKind::TailnetOnly);
        assert_eq!(entries[1].port, 10000);
        assert_eq!(entries[1].exposure, ExposureKind::FunnelPublic);
    }

    #[test]
    fn parses_tailscale_status_and_sorts_online_peers_first() {
        let sample = serde_json::json!({
            "BackendState": "Running",
            "Self": { "TailscaleIPs": ["100.64.0.1"] },
            "Peer": {
                "k1": { "HostName": "zeta", "TailscaleIPs": ["100.64.0.9"], "OS": "linux", "Online": false, "Active": false, "Relay": "tok" },
                "k2": { "HostName": "alpha", "TailscaleIPs": ["100.64.0.2"], "OS": "linux", "Online": true, "Active": true, "Relay": "" }
            }
        });
        let (online, self_ip, peers) = parse_tailscale_status(&sample);
        assert!(online);
        assert_eq!(self_ip.as_deref(), Some("100.64.0.1"));
        assert_eq!(peers.len(), 2);
        assert_eq!(peers[0].hostname, "alpha");
        assert!(peers[0].online);
        assert_eq!(peers[1].hostname, "zeta");
    }
}
