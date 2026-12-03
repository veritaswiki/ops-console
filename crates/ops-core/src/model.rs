use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Ok,
    Warn,
    Critical,
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ServiceScope {
    #[default]
    System,
    User,
    Http,
}

impl ServiceScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Http => "http",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogScope {
    #[default]
    System,
    User,
}

impl LogScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExposureKind {
    FunnelPublic,
    TailnetOnly,
    Loopback,
    AllInterfaces,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "UPPERCASE")]
pub enum StorageTier {
    #[serde(alias = "a")]
    A,
    #[serde(alias = "b")]
    B,
    #[serde(alias = "c")]
    C,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum NodeSource {
    Probe,
    Ssh,
    Inventory,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AlertCategory {
    Fleet,
    Services,
    Network,
    Keepalive,
    Storage,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostMetrics {
    pub hostname: String,
    pub uptime_secs: u64,
    pub cpu_cores: usize,
    pub load_1m: f64,
    pub load_5m: f64,
    pub load_15m: f64,
    pub cpu_user_pct: f64,
    pub cpu_system_pct: f64,
    pub cpu_steal_pct: f64,
    pub cpu_idle_pct: f64,
    pub mem_total_mib: u64,
    pub mem_used_mib: u64,
    pub mem_available_mib: u64,
    pub swap_total_mib: u64,
    pub swap_used_mib: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpinProbeResult {
    pub cpu_id: usize,
    pub wall_ms: u64,
    pub cpu_ms: u64,
    pub ratio_pct: f64,
    pub steal_pct: f64,
    pub throttled: bool,
    pub checked_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub name: String,
    pub scope: ServiceScope,
    pub active: bool,
    pub state: String,
    pub memory_mib: Option<f64>,
    pub http_url: Option<String>,
    pub http_code: Option<u16>,
    pub latency_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServicesReport {
    pub failed_system_units: Vec<String>,
    pub failed_user_units: Vec<String>,
    pub services: Vec<ServiceStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExposureEntry {
    pub port: u16,
    pub exposure: ExposureKind,
    pub target: String,
    pub protocol: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TailscalePeer {
    pub hostname: String,
    pub tailscale_ip: String,
    pub os: String,
    pub online: bool,
    pub active: bool,
    pub relay: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkExposureReport {
    pub tailscale_online: bool,
    pub tailscale_self_ip: Option<String>,
    pub peers: Vec<TailscalePeer>,
    pub exposures: Vec<ExposureEntry>,
    pub mihomo_version: Option<String>,
    pub mihomo_proxy_ok: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeepaliveReport {
    pub enabled: bool,
    pub remote_host: Option<String>,
    pub remote_service: Option<String>,
    pub remote_active: bool,
    pub status_text: String,
    pub recent_triggers: u32,
    pub local_steal_pct: f64,
    pub throttled_suspected: bool,
    pub last_spin_probe: Option<SpinProbeResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MountUsage {
    pub mount: String,
    pub filesystem: String,
    pub total_gib: f64,
    pub used_gib: f64,
    pub avail_gib: f64,
    pub used_pct: u8,
    pub severity: Severity,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageCandidate {
    pub tier: StorageTier,
    pub path: String,
    pub size_mib: u64,
    pub reason: String,
    pub protected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DockerDiskSummary {
    pub running_containers: u32,
    pub total_containers: u32,
    pub images_size: String,
    pub volumes_size: String,
    pub reclaimable_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageReport {
    pub mounts: Vec<MountUsage>,
    pub docker: Option<DockerDiskSummary>,
    pub candidates: Vec<StorageCandidate>,
    pub backup_freshness_hours: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FleetNodeSnapshot {
    pub id: String,
    pub display_name: String,
    pub role: String,
    pub ip: String,
    pub tailscale_ip: Option<String>,
    pub source: NodeSource,
    pub reachable: bool,
    pub cpu_cores: Option<usize>,
    pub mem_used_mib: Option<u64>,
    pub mem_total_mib: Option<u64>,
    pub mem_avail_mib: Option<u64>,
    pub disk_used_pct: Option<u8>,
    pub disk_avail_gib: Option<f64>,
    pub load_1m: Option<f64>,
    pub uptime_text: Option<String>,
    pub services: Vec<String>,
    pub last_seen: DateTime<Utc>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProbeHeartbeat {
    pub node_id: String,
    pub hostname: String,
    pub cpu_cores: usize,
    pub mem_used_mib: u64,
    pub mem_total_mib: u64,
    pub mem_avail_mib: u64,
    pub disk_used_pct: u8,
    pub disk_avail_gib: f64,
    pub load_1m: f64,
    pub uptime_secs: u64,
    pub services: Vec<String>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertItem {
    pub id: String,
    pub category: AlertCategory,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeseriesPoint {
    pub timestamp: DateTime<Utc>,
    pub cpu_user_pct: f64,
    pub cpu_steal_pct: f64,
    pub mem_used_pct: f64,
    pub root_disk_pct: u8,
    pub data_disk_pct: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub ok: bool,
    pub version: String,
    pub read_only: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogsResponse {
    pub unit: String,
    pub scope: LogScope,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpsSnapshot {
    pub version: String,
    pub read_only: bool,
    pub generated_at: DateTime<Utc>,
    pub overall: Severity,
    pub host: HostMetrics,
    pub services: ServicesReport,
    pub network: NetworkExposureReport,
    pub keepalive: KeepaliveReport,
    pub storage: StorageReport,
    pub fleet: Vec<FleetNodeSnapshot>,
    pub alerts: Vec<AlertItem>,
}
