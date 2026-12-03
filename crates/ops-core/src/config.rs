use crate::model::StorageTier;
use crate::telemetry::{
    SshHostKeyPolicy, is_valid_unit_name, strip_service_suffix, validate_ssh_target,
};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    pub tier: StorageTier,
    pub path: PathBuf,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FleetConfig {
    pub inventory_path: Option<PathBuf>,
    pub ssh_key: Option<PathBuf>,
    pub ssh_timeout_secs: u64,
    pub strict_host_key_checking: SshHostKeyPolicy,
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
            remote_service: "cloud-keepalive".to_string(),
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
            strict_host_key_checking: SshHostKeyPolicy::AcceptNew,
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
    #[serde(default)]
    ip: String,
    tailscale_ip: Option<String>,
    #[serde(default = "default_ssh_port")]
    ssh_port: u16,
    #[serde(default = "default_ssh_user")]
    ssh_user: String,
    #[serde(default = "default_role")]
    role: String,
    #[serde(default = "default_true")]
    managed: bool,
}

fn trim_non_empty(opt: &mut Option<String>) {
    *opt = opt
        .take()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
}

fn read_secret_file(env_key: &str) -> Result<Option<String>> {
    let Ok(path) = std::env::var(env_key) else {
        return Ok(None);
    };
    let trimmed_path = path.trim();
    if trimmed_path.is_empty() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(trimmed_path)
        .with_context(|| format!("failed to read secret file from {env_key}={trimmed_path}"))?;
    let secret = content.trim().to_string();
    Ok((!secret.is_empty()).then_some(secret))
}

impl OpsConfig {
    pub fn from_yaml_str(raw: &str) -> Result<Self> {
        let mut cfg: Self = serde_yaml::from_str(raw).context("failed to parse YAML config")?;
        cfg.normalize_and_validate()?;
        Ok(cfg)
    }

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

        if let Some(secret) = read_secret_file("OPS_API_TOKEN_FILE")? {
            cfg.security.api_token = Some(secret);
        }
        if let Ok(token) = std::env::var("OPS_API_TOKEN")
            && !token.trim().is_empty()
        {
            cfg.security.api_token = Some(token.trim().to_string());
        }

        if let Some(secret) = read_secret_file("OPS_PROBE_TOKEN_FILE")? {
            cfg.security.probe_token = Some(secret);
        }
        if let Ok(token) = std::env::var("OPS_PROBE_TOKEN")
            && !token.trim().is_empty()
        {
            cfg.security.probe_token = Some(token.trim().to_string());
        }

        if let Ok(ro) = std::env::var("OPS_READ_ONLY") {
            cfg.security.read_only = ro != "0" && !ro.eq_ignore_ascii_case("false");
        }

        if let Some(inv_path) = cfg.fleet.inventory_path.clone() {
            let resolved = if inv_path.exists() {
                Some(inv_path)
            } else if !inv_path.is_absolute() {
                path.and_then(Path::parent)
                    .map(|dir| dir.join(&inv_path))
                    .filter(|candidate| candidate.exists())
            } else {
                None
            };

            if let Some(existing_inv) = resolved {
                let loaded = load_ssot_inventory(&existing_inv)?;
                for node in loaded {
                    if !cfg
                        .fleet
                        .nodes
                        .iter()
                        .any(|existing| existing.id == node.id)
                    {
                        cfg.fleet.nodes.push(node);
                    }
                }
            }
        }

        cfg.normalize_and_validate()?;
        Ok(cfg)
    }

    pub fn normalize_and_validate(&mut self) -> Result<()> {
        trim_non_empty(&mut self.security.api_token);
        trim_non_empty(&mut self.security.probe_token);
        trim_non_empty(&mut self.local.mihomo_controller);
        trim_non_empty(&mut self.local.mihomo_proxy);
        trim_non_empty(&mut self.keepalive.ssh_target);

        self.server.host = self.server.host.trim().to_string();
        if self.server.host.is_empty() {
            bail!("server.host must not be empty");
        }

        self.server.sample_interval_secs = self.server.sample_interval_secs.max(10);
        self.server.fleet_poll_interval_secs = self.server.fleet_poll_interval_secs.max(10);
        self.fleet.ssh_timeout_secs = self.fleet.ssh_timeout_secs.clamp(2, 30);
        self.logs.default_lines = self.logs.default_lines.clamp(10, 500);

        if self.storage.critical_pct > 100 || self.storage.warn_pct > self.storage.critical_pct {
            bail!(
                "invalid storage thresholds: warn_pct ({}) must be <= critical_pct ({}) <= 100",
                self.storage.warn_pct,
                self.storage.critical_pct
            );
        }

        for unit in self
            .local
            .system_units
            .iter()
            .chain(self.local.user_units.iter())
            .chain(self.logs.allowed_units.iter())
        {
            if !is_valid_unit_name(unit) {
                bail!("invalid systemd unit name in config: '{unit}'");
            }
        }

        if self.keepalive.enabled {
            if !is_valid_unit_name(&self.keepalive.remote_service) {
                bail!(
                    "invalid keepalive.remote_service: '{}'",
                    self.keepalive.remote_service
                );
            }
            if let Some(ref target) = self.keepalive.ssh_target {
                validate_ssh_target(target)
                    .with_context(|| "invalid keepalive.ssh_target in config")?;
            }
        }

        for node in &mut self.fleet.nodes {
            node.id = node.id.trim().to_string();
            node.ip = node.ip.trim().to_string();
            node.ssh_user = node.ssh_user.trim().to_string();
            trim_non_empty(&mut node.tailscale_ip);
            if node.id.is_empty() {
                bail!("fleet node id must not be empty");
            }
            if node.managed {
                let host = node.tailscale_ip.as_deref().unwrap_or(&node.ip);
                let ssh_dest = format!("{}@{}", node.ssh_user, host);
                validate_ssh_target(&ssh_dest).with_context(|| {
                    format!("invalid SSH destination for fleet node '{}'", node.id)
                })?;
            }
        }

        Ok(())
    }

    /// Canonical allowlist check for `GET /api/logs`.
    pub fn is_unit_allowed(&self, unit: &str) -> bool {
        if !is_valid_unit_name(unit) {
            return false;
        }
        let clean = strip_service_suffix(unit);
        self.logs
            .allowed_units
            .iter()
            .chain(self.local.system_units.iter())
            .chain(self.local.user_units.iter())
            .any(|u| strip_service_suffix(u) == clean)
    }
}

pub fn load_ssot_inventory(path: &Path) -> Result<Vec<FleetNodeConfig>> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read SSOT inventory {}", path.display()))?;
    parse_ssot_inventory_str(&raw)
        .with_context(|| format!("failed to parse SSOT inventory {}", path.display()))
}

pub fn parse_ssot_inventory_str(raw: &str) -> Result<Vec<FleetNodeConfig>> {
    let inv: SsotInventoryFile = serde_yaml::from_str(raw)?;
    Ok(inv
        .hosts
        .into_iter()
        .map(|(id, h)| FleetNodeConfig {
            display_name: h.display_name.unwrap_or_else(|| id.clone()),
            id,
            ip: h.ip,
            tailscale_ip: h.tailscale_ip,
            ssh_port: h.ssh_port,
            ssh_user: h.ssh_user,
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
        assert_eq!(cfg.keepalive.remote_service, "cloud-keepalive");
    }

    #[test]
    fn parses_ssot_inventory_yaml_and_honors_ssh_user() {
        let yaml = r#"
hosts:
  edge-1:
    display_name: Edge Node 1
    ip: 198.51.100.10
    tailscale_ip: 100.64.0.10
    ssh_port: 2222
    ssh_user: ops
    role: relay
    managed: true
  edge-2:
    ip: 198.51.100.11
"#;
        let nodes = parse_ssot_inventory_str(yaml).unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].id, "edge-1");
        assert_eq!(nodes[0].ip, "198.51.100.10");
        assert_eq!(nodes[0].ssh_port, 2222);
        assert_eq!(nodes[0].ssh_user, "ops");
        assert_eq!(nodes[1].display_name, "edge-2");
        assert_eq!(nodes[1].ssh_user, "root");
    }

    #[test]
    fn normalizes_blank_tailscale_ip_and_accepts_tailscale_only_ssot_host() {
        let inv_yaml = r#"
hosts:
  ts-only-node:
    tailscale_ip: 100.64.0.42
    role: workstation
    managed: true
"#;
        let loaded = parse_ssot_inventory_str(inv_yaml).unwrap();
        let mut cfg = OpsConfig::default();
        cfg.fleet.nodes = loaded;
        cfg.fleet.nodes.push(FleetNodeConfig {
            id: "  edge-blank-ts  ".into(),
            display_name: "Edge Blank TS".into(),
            ip: " 198.51.100.25 ".into(),
            tailscale_ip: Some("   ".into()),
            ssh_port: 22,
            ssh_user: " root ".into(),
            role: "relay".into(),
            managed: true,
        });
        cfg.normalize_and_validate().unwrap();
        assert_eq!(cfg.fleet.nodes[0].ip, "");
        assert_eq!(
            cfg.fleet.nodes[0].tailscale_ip.as_deref(),
            Some("100.64.0.42")
        );
        assert_eq!(cfg.fleet.nodes[1].id, "edge-blank-ts");
        assert_eq!(cfg.fleet.nodes[1].ip, "198.51.100.25");
        assert_eq!(cfg.fleet.nodes[1].tailscale_ip, None);
    }

    #[test]
    fn example_yaml_parses_and_validates_cleanly() {
        let raw = include_str!("../../../ops-console.example.yaml");
        let cfg = OpsConfig::from_yaml_str(raw).unwrap();
        assert!(cfg.security.read_only);
        assert_eq!(cfg.server.host, "127.0.0.1");
        assert_eq!(cfg.storage.audit_paths.len(), 3);
        assert_eq!(cfg.storage.audit_paths[0].tier, StorageTier::A);
        assert!(cfg.is_unit_allowed("tailscaled"));
        assert!(cfg.is_unit_allowed("tailscaled.service"));
        assert!(cfg.is_unit_allowed("postgresql@16-main"));
        assert!(!cfg.is_unit_allowed("unlisted-service"));
        assert!(!cfg.is_unit_allowed("-f"));
    }

    #[test]
    fn rejects_invalid_thresholds_units_and_ssh_targets() {
        let bad_thresholds = r#"
storage:
  warn_pct: 95
  critical_pct: 85
"#;
        assert!(OpsConfig::from_yaml_str(bad_thresholds).is_err());

        let bad_unit = r#"
logs:
  allowed_units:
    - "--system"
"#;
        assert!(OpsConfig::from_yaml_str(bad_unit).is_err());

        let bad_ssh = r#"
keepalive:
  enabled: true
  ssh_target: "-oProxyCommand=id"
"#;
        assert!(OpsConfig::from_yaml_str(bad_ssh).is_err());

        let strict_yes =
            OpsConfig::from_yaml_str("fleet:\n  strict_host_key_checking: \"yes\"\n").unwrap();
        assert_eq!(
            strict_yes.fleet.strict_host_key_checking,
            SshHostKeyPolicy::Strict
        );

        let strict_bool =
            OpsConfig::from_yaml_str("fleet:\n  strict_host_key_checking: true\n").unwrap();
        assert_eq!(
            strict_bool.fleet.strict_host_key_checking,
            SshHostKeyPolicy::Strict
        );

        let accept_new =
            OpsConfig::from_yaml_str("fleet:\n  strict_host_key_checking: \"accept-new\"\n")
                .unwrap();
        assert_eq!(
            accept_new.fleet.strict_host_key_checking,
            SshHostKeyPolicy::AcceptNew
        );

        assert!(OpsConfig::from_yaml_str("fleet:\n  strict_host_key_checking: \"no\"\n").is_err());
        assert!(OpsConfig::from_yaml_str("fleet:\n  strict_host_key_checking: false\n").is_err());
    }
}
