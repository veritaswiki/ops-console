export type Severity = "ok" | "warn" | "critical" | "unknown";

export type ServiceScope = "system" | "user" | "http";

export type LogScope = "system" | "user";

export type ExposureKind =
  | "funnel_public"
  | "tailnet_only"
  | "loopback"
  | "all_interfaces";

export type StorageTier = "A" | "B" | "C";

export type NodeSource = "probe" | "ssh" | "inventory";

export type AlertCategory =
  | "fleet"
  | "services"
  | "network"
  | "keepalive"
  | "storage";

export interface HostMetrics {
  hostname: string;
  uptime_secs: number;
  cpu_cores: number;
  load_1m: number;
  load_5m: number;
  load_15m: number;
  cpu_user_pct: number;
  cpu_system_pct: number;
  cpu_steal_pct: number;
  cpu_idle_pct: number;
  mem_total_mib: number;
  mem_used_mib: number;
  mem_available_mib: number;
  swap_total_mib: number;
  swap_used_mib: number;
}

export interface SpinProbeResult {
  cpu_id: number;
  wall_ms: number;
  cpu_ms: number;
  ratio_pct: number;
  steal_pct: number;
  throttled: boolean;
  checked_at: string;
}

export interface ServiceStatus {
  name: string;
  scope: ServiceScope;
  active: boolean;
  state: string;
  memory_mib: number | null;
  http_url: string | null;
  http_code: number | null;
  latency_ms: number | null;
}

export interface ServicesReport {
  failed_system_units: string[];
  failed_user_units: string[];
  services: ServiceStatus[];
}

export interface ExposureEntry {
  port: number;
  exposure: ExposureKind;
  target: string;
  protocol: string;
  note: string;
}

export interface TailscalePeer {
  hostname: string;
  tailscale_ip: string;
  os: string;
  online: boolean;
  active: boolean;
  relay: string;
}

export interface NetworkExposureReport {
  tailscale_online: boolean;
  tailscale_self_ip: string | null;
  peers: TailscalePeer[];
  exposures: ExposureEntry[];
  mihomo_version: string | null;
  mihomo_proxy_ok: boolean | null;
}

export interface KeepaliveReport {
  enabled: boolean;
  remote_host: string | null;
  remote_service: string | null;
  remote_active: boolean;
  status_text: string;
  recent_triggers: number;
  local_steal_pct: number;
  throttled_suspected: boolean;
  last_spin_probe: SpinProbeResult | null;
}

export interface MountUsage {
  mount: string;
  filesystem: string;
  total_gib: number;
  used_gib: number;
  avail_gib: number;
  used_pct: number;
  severity: Severity;
}

export interface StorageCandidate {
  tier: StorageTier;
  path: string;
  size_mib: number;
  reason: string;
  protected: boolean;
}

export interface DockerDiskSummary {
  running_containers: number;
  total_containers: number;
  images_size: string;
  volumes_size: string;
  reclaimable_hint: string;
}

export interface StorageReport {
  mounts: MountUsage[];
  docker: DockerDiskSummary | null;
  candidates: StorageCandidate[];
  backup_freshness_hours: number | null;
}

export interface FleetNodeSnapshot {
  id: string;
  display_name: string;
  role: string;
  ip: string;
  tailscale_ip: string | null;
  source: NodeSource;
  reachable: boolean;
  cpu_cores: number | null;
  mem_used_mib: number | null;
  mem_total_mib: number | null;
  mem_avail_mib: number | null;
  disk_used_pct: number | null;
  disk_avail_gib: number | null;
  load_1m: number | null;
  uptime_text: string | null;
  services: string[];
  last_seen: string;
  error: string | null;
}

export interface ProbeHeartbeat {
  node_id: string;
  hostname: string;
  cpu_cores: number;
  mem_used_mib: number;
  mem_total_mib: number;
  mem_avail_mib: number;
  disk_used_pct: number;
  disk_avail_gib: number;
  load_1m: number;
  uptime_secs: number;
  services: string[];
  timestamp: string;
}

export interface AlertItem {
  id: string;
  category: AlertCategory;
  severity: Severity;
  title: string;
  detail: string;
  timestamp: string;
}

export interface TimeseriesPoint {
  timestamp: string;
  cpu_user_pct: number;
  cpu_steal_pct: number;
  mem_used_pct: number;
  root_disk_pct: number;
  data_disk_pct: number | null;
}

export interface HealthResponse {
  ok: boolean;
  version: string;
  read_only: boolean;
}

export interface LogsResponse {
  unit: string;
  scope: LogScope;
  lines: string[];
}

export interface OpsSnapshot {
  version: string;
  read_only: boolean;
  generated_at: string;
  overall: Severity;
  host: HostMetrics;
  services: ServicesReport;
  network: NetworkExposureReport;
  keepalive: KeepaliveReport;
  storage: StorageReport;
  fleet: FleetNodeSnapshot[];
  alerts: AlertItem[];
}
