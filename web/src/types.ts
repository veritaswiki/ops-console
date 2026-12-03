export type Severity = "ok" | "warn" | "critical" | "unknown";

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
  scope: string;
  active: boolean;
  state: string;
  memory_mib: number | null;
  http_url: string | null;
  http_code: number | null;
  latency_ms: number | null;
}

export interface ExposureEntry {
  port: number;
  exposure: "funnel_public" | "tailnet_only" | "loopback" | "all_interfaces";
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
  tier: string;
  path: string;
  size_mib: number;
  reason: string;
  protected: boolean;
}

export interface FleetNodeSnapshot {
  id: string;
  display_name: string;
  role: string;
  ip: string;
  tailscale_ip: string | null;
  source: string;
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

export interface AlertItem {
  id: string;
  category: string;
  severity: Severity;
  title: string;
  detail: string;
  timestamp: string;
}

export interface OpsSnapshot {
  version: string;
  read_only: boolean;
  generated_at: string;
  overall: Severity;
  host: HostMetrics;
  services: {
    failed_system_units: string[];
    failed_user_units: string[];
    services: ServiceStatus[];
  };
  network: {
    tailscale_online: boolean;
    tailscale_self_ip: string | null;
    peers: TailscalePeer[];
    exposures: ExposureEntry[];
    mihomo_version: string | null;
    mihomo_proxy_ok: boolean | null;
  };
  keepalive: {
    enabled: boolean;
    remote_host: string | null;
    remote_service: string | null;
    remote_active: boolean;
    status_text: string;
    recent_triggers: number;
    local_steal_pct: number;
    throttled_suspected: boolean;
    last_spin_probe: SpinProbeResult | null;
  };
  storage: {
    mounts: MountUsage[];
    docker: {
      running_containers: number;
      total_containers: number;
      images_size: string;
      volumes_size: string;
      reclaimable_hint: string;
    } | null;
    candidates: StorageCandidate[];
    backup_freshness_hours: number | null;
  };
  fleet: FleetNodeSnapshot[];
  alerts: AlertItem[];
}
