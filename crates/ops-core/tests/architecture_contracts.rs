use chrono::Utc;
use ops_core::model::{
    AlertCategory, AlertItem, DockerDiskSummary, ExposureEntry, ExposureKind, FleetNodeSnapshot,
    HealthResponse, HostMetrics, KeepaliveReport, LogScope, LogsResponse, MountUsage,
    NetworkExposureReport, NodeSource, OpsSnapshot, ProbeHeartbeat, ServiceScope, ServiceStatus,
    ServicesReport, Severity, SpinProbeResult, StorageCandidate, StorageReport, StorageTier,
    TailscalePeer, TimeseriesPoint,
};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn json_keys<T: Serialize>(value: &T) -> BTreeSet<String> {
    let v = serde_json::to_value(value).expect("serialize model");
    v.as_object()
        .expect("struct must serialize to JSON object")
        .keys()
        .cloned()
        .collect()
}

fn enum_wire_strings<T: Serialize>(variants: &[T]) -> BTreeSet<String> {
    variants
        .iter()
        .map(|v| {
            serde_json::to_value(v)
                .expect("serialize enum")
                .as_str()
                .expect("enum variant must serialize to JSON string")
                .to_string()
        })
        .collect()
}

fn parse_ts_interfaces(ts_src: &str) -> BTreeMap<String, BTreeSet<String>> {
    let iface_re =
        Regex::new(r"(?ms)^export interface (\w+)\s*\{(.*?)^\}").expect("valid interface regex");
    let field_re = Regex::new(r"(?m)^\s*(\w+)\??\s*:").expect("valid field regex");

    let mut out = BTreeMap::new();
    for caps in iface_re.captures_iter(ts_src) {
        let name = caps[1].to_string();
        let body = &caps[2];
        let fields = field_re
            .captures_iter(body)
            .map(|c| c[1].to_string())
            .collect();
        out.insert(name, fields);
    }
    out
}

fn parse_ts_string_unions(ts_src: &str) -> BTreeMap<String, BTreeSet<String>> {
    let type_re = Regex::new(r"(?ms)^export type (\w+)\s*=\s*([^;]+);").expect("valid type regex");
    let str_re = Regex::new(r#""([^"]+)""#).expect("valid string literal regex");

    let mut out = BTreeMap::new();
    for caps in type_re.captures_iter(ts_src) {
        let name = caps[1].to_string();
        let rhs = &caps[2];
        let literals: BTreeSet<String> = str_re
            .captures_iter(rhs)
            .map(|c| c[1].to_string())
            .collect();
        if !literals.is_empty() {
            out.insert(name, literals);
        }
    }
    out
}

#[test]
fn rust_wire_models_match_typescript_interfaces_1_to_1() {
    let now = Utc::now();
    let host = HostMetrics {
        hostname: "local".into(),
        uptime_secs: 60,
        cpu_cores: 2,
        load_1m: 0.1,
        load_5m: 0.1,
        load_15m: 0.1,
        cpu_user_pct: 1.0,
        cpu_system_pct: 0.5,
        cpu_steal_pct: 0.0,
        cpu_idle_pct: 98.5,
        mem_total_mib: 1024,
        mem_used_mib: 256,
        mem_available_mib: 768,
        swap_total_mib: 0,
        swap_used_mib: 0,
    };
    let spin = SpinProbeResult {
        cpu_id: 0,
        wall_ms: 1000,
        cpu_ms: 990,
        ratio_pct: 99.0,
        steal_pct: 0.0,
        throttled: false,
        checked_at: now,
    };
    let svc = ServiceStatus {
        name: "tailscaled".into(),
        scope: ServiceScope::System,
        active: true,
        state: "active".into(),
        memory_mib: Some(24.0),
        http_url: None,
        http_code: None,
        latency_ms: None,
    };
    let services = ServicesReport {
        failed_system_units: vec![],
        failed_user_units: vec![],
        services: vec![svc.clone()],
    };
    let exposure = ExposureEntry {
        port: 443,
        exposure: ExposureKind::TailnetOnly,
        target: "http://127.0.0.1:4320".into(),
        protocol: "https".into(),
        note: "tailnet".into(),
    };
    let peer = TailscalePeer {
        hostname: "peer-1".into(),
        tailscale_ip: "100.64.0.2".into(),
        os: "linux".into(),
        online: true,
        active: true,
        relay: String::new(),
    };
    let network = NetworkExposureReport {
        tailscale_online: true,
        tailscale_self_ip: Some("100.64.0.1".into()),
        peers: vec![peer.clone()],
        exposures: vec![exposure.clone()],
        mihomo_version: None,
        mihomo_proxy_ok: None,
    };
    let keepalive = KeepaliveReport {
        enabled: false,
        remote_host: None,
        remote_service: None,
        remote_active: false,
        status_text: "disabled".into(),
        recent_triggers: 0,
        local_steal_pct: 0.0,
        throttled_suspected: false,
        last_spin_probe: Some(spin.clone()),
    };
    let mount = MountUsage {
        mount: "/".into(),
        filesystem: "/dev/vda1".into(),
        total_gib: 40.0,
        used_gib: 10.0,
        avail_gib: 30.0,
        used_pct: 25,
        severity: Severity::Ok,
    };
    let candidate = StorageCandidate {
        tier: StorageTier::A,
        path: "/tmp/cache".into(),
        size_mib: 128,
        reason: "cache".into(),
        protected: false,
    };
    let docker = DockerDiskSummary {
        running_containers: 1,
        total_containers: 1,
        images_size: "100MB".into(),
        volumes_size: "0B".into(),
        reclaimable_hint: "0B".into(),
    };
    let storage = StorageReport {
        mounts: vec![mount.clone()],
        docker: Some(docker.clone()),
        candidates: vec![candidate.clone()],
        backup_freshness_hours: Some(2.0),
    };
    let fleet_node = FleetNodeSnapshot {
        id: "edge-1".into(),
        display_name: "Edge 1".into(),
        role: "relay".into(),
        ip: "198.51.100.10".into(),
        tailscale_ip: Some("100.64.0.10".into()),
        source: NodeSource::Probe,
        reachable: true,
        cpu_cores: Some(1),
        mem_used_mib: Some(180),
        mem_total_mib: Some(512),
        mem_avail_mib: Some(332),
        disk_used_pct: Some(40),
        disk_avail_gib: Some(8.0),
        load_1m: Some(0.05),
        uptime_text: Some("1d 0h".into()),
        services: vec!["sing-box".into()],
        last_seen: now,
        error: None,
    };
    let hb = ProbeHeartbeat {
        node_id: "edge-1".into(),
        hostname: "edge-1".into(),
        cpu_cores: 1,
        mem_used_mib: 180,
        mem_total_mib: 512,
        mem_avail_mib: 332,
        disk_used_pct: 40,
        disk_avail_gib: 8.0,
        load_1m: 0.05,
        uptime_secs: 86_400,
        services: vec!["sing-box".into()],
        timestamp: now,
    };
    let alert = AlertItem {
        id: "disk-/".into(),
        category: AlertCategory::Storage,
        severity: Severity::Warn,
        title: "Disk pressure".into(),
        detail: "detail".into(),
        timestamp: now,
    };
    let ts_point = TimeseriesPoint {
        timestamp: now,
        cpu_user_pct: 1.0,
        cpu_steal_pct: 0.0,
        mem_used_pct: 25.0,
        root_disk_pct: 25,
        data_disk_pct: None,
    };
    let health = HealthResponse {
        ok: true,
        version: "1.0.0".into(),
        read_only: true,
    };
    let logs = LogsResponse {
        unit: "tailscaled".into(),
        scope: LogScope::System,
        lines: vec![],
    };
    let snap = OpsSnapshot {
        version: "1.0.0".into(),
        read_only: true,
        generated_at: now,
        overall: Severity::Ok,
        host: host.clone(),
        services: services.clone(),
        network: network.clone(),
        keepalive: keepalive.clone(),
        storage: storage.clone(),
        fleet: vec![fleet_node.clone()],
        alerts: vec![alert.clone()],
    };

    let rust_models: BTreeMap<String, BTreeSet<String>> = BTreeMap::from([
        ("HostMetrics".into(), json_keys(&host)),
        ("SpinProbeResult".into(), json_keys(&spin)),
        ("ServiceStatus".into(), json_keys(&svc)),
        ("ServicesReport".into(), json_keys(&services)),
        ("ExposureEntry".into(), json_keys(&exposure)),
        ("TailscalePeer".into(), json_keys(&peer)),
        ("NetworkExposureReport".into(), json_keys(&network)),
        ("KeepaliveReport".into(), json_keys(&keepalive)),
        ("MountUsage".into(), json_keys(&mount)),
        ("StorageCandidate".into(), json_keys(&candidate)),
        ("DockerDiskSummary".into(), json_keys(&docker)),
        ("StorageReport".into(), json_keys(&storage)),
        ("FleetNodeSnapshot".into(), json_keys(&fleet_node)),
        ("ProbeHeartbeat".into(), json_keys(&hb)),
        ("AlertItem".into(), json_keys(&alert)),
        ("TimeseriesPoint".into(), json_keys(&ts_point)),
        ("HealthResponse".into(), json_keys(&health)),
        ("LogsResponse".into(), json_keys(&logs)),
        ("OpsSnapshot".into(), json_keys(&snap)),
    ]);

    let ts_path = repo_root().join("web/src/types.ts");
    let ts_src = std::fs::read_to_string(&ts_path).expect("read web/src/types.ts");
    let ts_interfaces = parse_ts_interfaces(&ts_src);

    let rust_names: BTreeSet<_> = rust_models.keys().cloned().collect();
    let ts_names: BTreeSet<_> = ts_interfaces.keys().cloned().collect();
    assert_eq!(
        rust_names, ts_names,
        "Rust wire structs and web/src/types.ts exported interfaces drifted"
    );

    for (name, rust_fields) in &rust_models {
        let ts_fields = &ts_interfaces[name];
        assert_eq!(
            rust_fields, ts_fields,
            "Field mismatch between Rust struct `{name}` and TypeScript interface `{name}`"
        );
    }
}

#[test]
fn rust_wire_enums_match_typescript_string_unions_1_to_1() {
    let rust_enums: BTreeMap<String, BTreeSet<String>> = BTreeMap::from([
        (
            "Severity".into(),
            enum_wire_strings(&[
                Severity::Ok,
                Severity::Warn,
                Severity::Critical,
                Severity::Unknown,
            ]),
        ),
        (
            "ServiceScope".into(),
            enum_wire_strings(&[ServiceScope::System, ServiceScope::User, ServiceScope::Http]),
        ),
        (
            "LogScope".into(),
            enum_wire_strings(&[LogScope::System, LogScope::User]),
        ),
        (
            "ExposureKind".into(),
            enum_wire_strings(&[
                ExposureKind::FunnelPublic,
                ExposureKind::TailnetOnly,
                ExposureKind::Loopback,
                ExposureKind::AllInterfaces,
            ]),
        ),
        (
            "StorageTier".into(),
            enum_wire_strings(&[StorageTier::A, StorageTier::B, StorageTier::C]),
        ),
        (
            "NodeSource".into(),
            enum_wire_strings(&[NodeSource::Probe, NodeSource::Ssh, NodeSource::Inventory]),
        ),
        (
            "AlertCategory".into(),
            enum_wire_strings(&[
                AlertCategory::Fleet,
                AlertCategory::Services,
                AlertCategory::Network,
                AlertCategory::Keepalive,
                AlertCategory::Storage,
            ]),
        ),
    ]);

    let ts_path = repo_root().join("web/src/types.ts");
    let ts_src = std::fs::read_to_string(&ts_path).expect("read web/src/types.ts");
    let ts_unions = parse_ts_string_unions(&ts_src);

    for (name, expected_variants) in &rust_enums {
        let actual = ts_unions
            .get(name)
            .unwrap_or_else(|| panic!("missing export type {name} in web/src/types.ts"));
        assert_eq!(
            expected_variants, actual,
            "Variant mismatch between Rust enum `{name}` and TypeScript union `{name}`"
        );
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("read_dir");
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn repository_enforces_exec_probe_footprint_and_ip_sanitization_invariants() {
    let root = repo_root();

    // 1. Only crates/ops-core/src/exec.rs may opt out of clippy::disallowed_methods,
    //    and no Rust source file in src/ may invoke `sh -c` or `bash -c`.
    let mut rs_files = Vec::new();
    for crate_src in [
        root.join("crates/ops-core/src"),
        root.join("crates/ops-probe/src"),
        root.join("crates/ops-server/src"),
    ] {
        collect_rs_files(&crate_src, &mut rs_files);
    }

    let canonical_exec = root.join("crates/ops-core/src/exec.rs");
    let shell_flag_re = Regex::new(r#"run_cmd\(\s*"(sh|bash|zsh)""#).expect("valid shell regex");

    for file in &rs_files {
        let content = std::fs::read_to_string(file).expect("read rs file");
        if file != &canonical_exec {
            assert!(
                !content.contains("disallowed_methods"),
                "{} must not bypass clippy::disallowed_methods; use ops_core::exec::run_cmd",
                file.display()
            );
        }
        assert!(
            !shell_flag_re.is_match(&content),
            "{} must not invoke a shell via run_cmd",
            file.display()
        );
    }

    // 2. ops-probe must keep default-features = false on ops-core to stay micro-RAM lean.
    let probe_toml = std::fs::read_to_string(root.join("crates/ops-probe/Cargo.toml"))
        .expect("probe Cargo.toml");
    assert!(
        probe_toml.contains("default-features = false"),
        "ops-probe must depend on ops-core with default-features = false"
    );

    // 3. HTTP API surface must remain strictly read-only (zero self-update routes in api.rs).
    let api_rs = std::fs::read_to_string(root.join("crates/ops-server/src/api.rs"))
        .expect("read ops-server/src/api.rs");
    for forbidden in [
        "run_self_update",
        "ops_core::update",
        "self-update",
        "self_update",
    ] {
        assert!(
            !api_rs.contains(forbidden),
            "crates/ops-server/src/api.rs must not expose self-update over HTTP (found '{forbidden}')"
        );
    }

    // 4. Example config & systemd units must only contain loopback, RFC6598 Tailnet (100.64.x.x),
    //    or RFC5737 documentation IPs (192.0.2.x, 198.51.100.x, 203.0.113.x).
    let ipv4_re = Regex::new(r"\b(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})\b").expect("ipv4 regex");
    for rel in [
        "ops-console.example.yaml",
        "deploy/ops-console.service",
        "deploy/ops-console-update.service",
        "deploy/ops-console-update.timer",
        "deploy/ops-probe.service",
        "deploy/ops-probe-update.service",
        "deploy/ops-probe-update.timer",
    ] {
        let raw = std::fs::read_to_string(root.join(rel)).expect("read config/service");
        for caps in ipv4_re.captures_iter(&raw) {
            let ip = &caps[1];
            let allowed = ip == "127.0.0.1"
                || ip.starts_with("100.64.")
                || ip.starts_with("192.0.2.")
                || ip.starts_with("198.51.100.")
                || ip.starts_with("203.0.113.");
            assert!(
                allowed,
                "disallowed non-documentation IP '{ip}' found in {rel}"
            );
        }
    }
}
