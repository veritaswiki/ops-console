use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OpsConfig {
    pub server: ServerConfig,
    pub security: SecurityConfig,
    pub local: LocalConfig,
    pub keepalive: KeepaliveConfig,
    pub storage: StorageConfig,
    pub fleet: FleetConfig,
    pub logs: LogsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub sample_interval_secs: u64,
    pub fleet_poll_interval_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SecurityConfig {
    pub read_only: bool,
    pub api_token: Option<String>,
    pub probe_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalConfig {
    pub xdg_runtime_dir: String,
    pub system_units: Vec<String>,
    pub user_units: Vec<String>,
    pub http_probes: Vec<HttpProbeTarget>,
    pub mihomo_controller: Option<String>,
    pub mihomo_proxy: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpProbeTarget {
    pub name: String,
    pub url: String,
    #[serde(default = "default_ok_codes")]
    pub ok_codes: Vec<u16>,
}

fn default_ok_codes() -> Vec<u16> {
    vec![200, 204]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct KeepaliveConfig {
    pub enabled: bool,
    pub ssh_target: Option<String>,
    pub ssh_port: u16,
    pub ssh_key: Option<PathBuf>,
    pub remote_service: String,
    pub steal_warn_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    pub mounts: Vec<String>,
    pub warn_pct: u8,
    pub critical_pct: u8,
    pub backup_dir: Option<PathBuf>,
    pub backup_max_age_hours: f64,
    pub protected_paths: Vec<PathBuf>,
    pub audit_paths: Vec<AuditPathRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditPathRule {
    pub tier: String, // "A" | "B" | "C"
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetConfig {
    pub inventory_path: Option<PathBuf>,
    pub ssh_key: Option<PathBuf>,
    pub ssh_timeout_secs: u64,
    pub nodes: Vec<FleetNodeConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetNodeConfig {
    pub id: String,
    pub display_name: String,
    pub ip: String,
    pub tailscale_ip: Option<String>,
    #[serde(default = "default_ssh_port")]
    pub ssh_port: u16,
    #[serde(default = "default_ssh_user")]
    pub ssh_user: String,
    #[serde(default = "default_role")]
    pub role: String,
    #[serde(default = "default_true")]
    pub managed: bool,
}

fn default_ssh_port() -> u16 {
    22
}
fn default_ssh_user() -> String {
    "root".to_string()
}
fn default_role() -> String {
    "node".to_string()
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LogsConfig {
    pub allowed_units: Vec<String>,
    pub default_lines: usize,
}

impl Default for OpsConfig {
    fn default() -> Self {
        Self {
            server: ServerConfig::default(),
            security: SecurityConfig::default(),
            local: LocalConfig::default(),
            keepalive: KeepaliveConfig::default(),
            storage: StorageConfig::default(),
            fleet: FleetConfig::default(),
            logs: LogsConfig::default(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 4320,
            data_dir: PathBuf::from("./data"),
            sample_interval_secs: 30,
            fleet_poll_interval_secs: 60,
        }
    }
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            read_only: true,
            api_token: None,
            probe_token: None,
        }
    }
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            xdg_runtime_dir: "/run/user/1000".to_string(),
            system_units: vec![],
            user_units: vec![],
            http_probes: vec![],
            mihomo_controller: None,
            mihomo_proxy: None,
        }
    }
}

impl Default for KeepaliveConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            ssh_target: None,
            ssh_port: 22,
            ssh_key: None,
            remote_service: "ctyun-dashboard".to_string(),
            steal_warn_pct: 35.0,
        }
    }
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            mounts: vec!["/".to_string()],
            warn_pct: 80,
            critical_pct: 90,
            backup_dir: None,
            backup_max_age_hours: 26.0,
            protected_paths: vec![],
            audit_paths: vec![],
        }
    }
}

impl Default for FleetConfig {
    fn default() -> Self {
        Self {
            inventory_path: None,
            ssh_key: None,
            ssh_timeout_secs: 5,
            nodes: vec![],
        }
    }
}

impl Default for LogsConfig {
    fn default() -> Self {
        Self {
            allowed_units: vec!["ssh".to_string(), "tailscaled".to_string()],
            default_lines: 100,
        }
    }
}

#[derive(Debug, Deserialize)]
struct SsotInventoryFile {
    #[serde(default)]
    hosts: BTreeMap<String, SsotHostEntry>,
}

#[derive(Debug, Deserialize)]
struct SsotHostEntry {
    display_name: Option<String>,
    ip: String,
    tailscale_ip: Option<String>,
    #[serde(default = "default_ssh_port")]
    ssh_port: u16,
    #[serde(default = "default_role")]
    role: String,
    #[serde(default = "default_true")]
    managed: bool,
}

impl OpsConfig {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = match path {
            Some(p) => {
                let raw = std::fs::read_to_string(p)
                    .with_context(|| format!("failed to read config {}", p.display()))?;
                serde_yaml::from_str::<OpsConfig>(&raw)
                    .with_context(|| format!("failed to parse YAML config {}", p.display()))?
            }
            None => OpsConfig::default(),
        };

        if let Ok(token) = std::env::var("OPS_API_TOKEN")
            && !token.is_empty()
        {
            cfg.security.api_token = Some(token);
        }
        if let Ok(token) = std::env::var("OPS_PROBE_TOKEN")
            && !token.is_empty()
        {
            cfg.security.probe_token = Some(token);
        }
        if let Ok(ro) = std::env::var("OPS_READ_ONLY") {
            cfg.security.read_only = ro != "0" && !ro.eq_ignore_ascii_case("false");
        }

        if let Some(inv_path) = cfg.fleet.inventory_path.clone()
            && inv_path.exists()
        {
            let loaded = load_ssot_inventory(&inv_path)?;
            for node in loaded {
                if !cfg.fleet.nodes.iter().any(|existing| existing.id == node.id) {
                    cfg.fleet.nodes.push(node);
                }
            }
        }

        Ok(cfg)
    }
}

pub fn load_ssot_inventory(path: &Path) -> Result<Vec<FleetNodeConfig>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read SSOT inventory {}", path.display()))?;
    let inv: SsotInventoryFile = serde_yaml::from_str(&raw)
        .with_context(|| format!("failed to parse SSOT inventory {}", path.display()))?;

    Ok(inv
        .hosts
        .into_iter()
        .map(|(id, h)| FleetNodeConfig {
            display_name: h.display_name.unwrap_or_else(|| id.clone()),
            id,
            ip: h.ip,
            tailscale_ip: h.tailscale_ip,
            ssh_port: h.ssh_port,
            ssh_user: "root".to_string(),
            role: h.role,
            managed: h.managed,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_read_only_and_loopback() {
        let cfg = OpsConfig::default();
        assert!(cfg.security.read_only);
        assert_eq!(cfg.server.host, "127.0.0.1");
        assert_eq!(cfg.server.port, 4320);
    }

    #[test]
    fn parses_ssot_inventory_yaml() {
        let yaml = r#"
hosts:
  edge-1:
    display_name: Edge Node 1
    ip: 198.51.100.10
    tailscale_ip: 100.64.0.10
    ssh_port: 2222
    role: relay
    managed: true
"#;
        let inv: SsotInventoryFile = serde_yaml::from_str(yaml).unwrap();
        assert_eq!(inv.hosts.len(), 1);
        let h = &inv.hosts["edge-1"];
        assert_eq!(h.ip, "198.51.100.10");
        assert_eq!(h.ssh_port, 2222);
    }
}
