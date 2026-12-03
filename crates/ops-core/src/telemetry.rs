use anyhow::{Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use std::fmt;
use std::path::Path;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SshHostKeyPolicy {
    Strict,
    #[default]
    AcceptNew,
}

impl SshHostKeyPolicy {
    pub fn as_ssh_option(self) -> &'static str {
        match self {
            Self::Strict => "StrictHostKeyChecking=yes",
            Self::AcceptNew => "StrictHostKeyChecking=accept-new",
        }
    }

    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::Strict => "yes",
            Self::AcceptNew => "accept-new",
        }
    }
}

impl Serialize for SshHostKeyPolicy {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_config_str())
    }
}

impl<'de> Deserialize<'de> for SshHostKeyPolicy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct PolicyVisitor;

        impl de::Visitor<'_> for PolicyVisitor {
            type Value = SshHostKeyPolicy;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(r#""yes" or "accept-new""#)
            }

            fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<Self::Value, E> {
                if v {
                    Ok(SshHostKeyPolicy::Strict)
                } else {
                    Err(E::custom(
                        "disabling SSH host key checking (false/no) is not permitted; use \"yes\" or \"accept-new\"",
                    ))
                }
            }

            fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> {
                match v.trim().to_ascii_lowercase().as_str() {
                    "yes" | "strict" | "true" => Ok(SshHostKeyPolicy::Strict),
                    "accept-new" | "accept_new" => Ok(SshHostKeyPolicy::AcceptNew),
                    "no" | "off" | "false" => Err(E::custom(
                        "disabling SSH host key checking is not permitted; use \"yes\" or \"accept-new\"",
                    )),
                    other => Err(E::unknown_variant(other, &["yes", "accept-new"])),
                }
            }
        }

        deserializer.deserialize_any(PolicyVisitor)
    }
}

pub const BYTES_PER_MIB: f64 = 1_048_576.0;
pub const BYTES_PER_GIB: f64 = 1_073_741_824.0;
pub const MAX_REPORTED_SERVICES: usize = 20;

/// Canonical list of OS / cloud-agent daemon prefixes filtered out when
/// summarizing business workloads on fleet nodes (`ops-probe` and SSH fallback).
pub const SYSTEM_NOISE_UNIT_PREFIXES: &[&str] = &[
    "systemd-",
    "dbus",
    "ssh",
    "cron",
    "rsyslog",
    "getty",
    "serial-getty",
    "user@",
    "polkit",
    "networkd",
    "resolved",
    "snapd",
    "unattended",
    "irqbalance",
    "acpid",
    "atd",
    "cloud-",
    "chrony",
    "ntp",
    "ufw",
    "fail2ban",
    "apparmor",
    "auditd",
    "multipathd",
    "qemu-guest",
    "containerd",
    "docker",
    "tailscaled",
    "tat_agent",
    "qcloud",
    "barad",
    "sgagent",
    "ydservice",
    "hostguard",
    "volc",
    "fwupd",
    "upower",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CpuSample {
    pub user: u64,
    pub nice: u64,
    pub system: u64,
    pub idle: u64,
    pub iowait: u64,
    pub irq: u64,
    pub softirq: u64,
    pub steal: u64,
}

impl CpuSample {
    pub fn total(self) -> u64 {
        self.user
            .saturating_add(self.nice)
            .saturating_add(self.system)
            .saturating_add(self.idle)
            .saturating_add(self.iowait)
            .saturating_add(self.irq)
            .saturating_add(self.softirq)
            .saturating_add(self.steal)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemSummary {
    pub mem_total_mib: u64,
    pub mem_available_mib: u64,
    pub mem_used_mib: u64,
    pub swap_total_mib: u64,
    pub swap_used_mib: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DfStat {
    pub filesystem: String,
    pub mount: String,
    pub total_gib: f64,
    pub used_gib: f64,
    pub avail_gib: f64,
    pub used_pct: u8,
}

pub fn round1(v: f64) -> f64 {
    if v.is_finite() {
        (v * 10.0).round() / 10.0
    } else {
        0.0
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    if days > 0 {
        format!("{days}d {hours}h")
    } else {
        let mins = (secs % 3_600) / 60;
        format!("{hours}h {mins}m")
    }
}

pub fn parse_hostname_or(raw: Option<&str>, fallback: &str) -> String {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

pub fn read_hostname(fallback: &str) -> String {
    let raw = std::fs::read_to_string("/etc/hostname").ok();
    parse_hostname_or(raw.as_deref(), fallback)
}

pub fn read_cpu_cores() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
}

pub fn parse_meminfo(raw: &str) -> MemSummary {
    let mut mem_total_kb = 0u64;
    let mut mem_avail_kb = None::<u64>;
    let mut mem_free_kb = 0u64;
    let mut buffers_kb = 0u64;
    let mut cached_kb = 0u64;
    let mut swap_total_kb = 0u64;
    let mut swap_free_kb = 0u64;

    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else {
            continue;
        };
        let val = parts
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(0);
        match key {
            "MemTotal:" => mem_total_kb = val,
            "MemAvailable:" => mem_avail_kb = Some(val),
            "MemFree:" => mem_free_kb = val,
            "Buffers:" => buffers_kb = val,
            "Cached:" => cached_kb = val,
            "SwapTotal:" => swap_total_kb = val,
            "SwapFree:" => swap_free_kb = val,
            _ => {}
        }
    }

    let effective_avail_kb = mem_avail_kb
        .unwrap_or_else(|| {
            mem_free_kb
                .saturating_add(buffers_kb)
                .saturating_add(cached_kb)
        })
        .min(mem_total_kb);

    let mem_total_mib = mem_total_kb / 1024;
    let mem_available_mib = effective_avail_kb / 1024;
    let mem_used_mib = mem_total_mib.saturating_sub(mem_available_mib);
    let swap_total_mib = swap_total_kb / 1024;
    let swap_free_mib = swap_free_kb / 1024;
    let swap_used_mib = swap_total_mib.saturating_sub(swap_free_mib);

    MemSummary {
        mem_total_mib,
        mem_available_mib,
        mem_used_mib,
        swap_total_mib,
        swap_used_mib,
    }
}

pub fn read_meminfo() -> MemSummary {
    let raw = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    parse_meminfo(&raw)
}

pub fn parse_loadavg(raw: &str) -> (f64, f64, f64) {
    let mut it = raw.split_whitespace();
    let parse_next = |iter: &mut std::str::SplitWhitespace<'_>| -> f64 {
        iter.next()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    (
        parse_next(&mut it),
        parse_next(&mut it),
        parse_next(&mut it),
    )
}

pub fn read_loadavg() -> (f64, f64, f64) {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .map(|s| parse_loadavg(&s))
        .unwrap_or((0.0, 0.0, 0.0))
}

pub fn parse_uptime_secs(raw: &str) -> u64 {
    raw.split_whitespace()
        .next()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|f| f as u64)
        .unwrap_or(0)
}

pub fn read_uptime_secs() -> u64 {
    std::fs::read_to_string("/proc/uptime")
        .ok()
        .map(|s| parse_uptime_secs(&s))
        .unwrap_or(0)
}

pub fn parse_proc_stat_cpu(raw: &str, prefix: &str) -> Option<CpuSample> {
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(label) = parts.next() else {
            continue;
        };
        if label == prefix {
            let nums: Vec<u64> = parts.filter_map(|p| p.parse().ok()).collect();
            if nums.len() >= 8 {
                return Some(CpuSample {
                    user: nums[0],
                    nice: nums[1],
                    system: nums[2],
                    idle: nums[3],
                    iowait: nums[4],
                    irq: nums[5],
                    softirq: nums[6],
                    steal: nums[7],
                });
            }
        }
    }
    None
}

pub fn read_proc_stat_cpu(prefix: &str) -> Option<CpuSample> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
    parse_proc_stat_cpu(&raw, prefix)
}

pub fn compute_cpu_pcts(prev: CpuSample, curr: CpuSample) -> (f64, f64, f64, f64) {
    let d_total = curr.total().saturating_sub(prev.total());
    if d_total == 0 {
        return (0.0, 0.0, 0.0, 100.0);
    }
    let dt = d_total as f64;
    let user = ((curr.user.saturating_sub(prev.user) + curr.nice.saturating_sub(prev.nice)) as f64
        / dt)
        * 100.0;
    let sys = ((curr.system.saturating_sub(prev.system)
        + curr.irq.saturating_sub(prev.irq)
        + curr.softirq.saturating_sub(prev.softirq)) as f64
        / dt)
        * 100.0;
    let steal = (curr.steal.saturating_sub(prev.steal) as f64 / dt) * 100.0;
    let idle = ((curr.idle.saturating_sub(prev.idle) + curr.iowait.saturating_sub(prev.iowait))
        as f64
        / dt)
        * 100.0;
    (round1(user), round1(sys), round1(steal), round1(idle))
}

pub fn parse_thread_cpu_time_ms(raw: &str) -> u64 {
    // /proc/thread-self/stat fields after ')': state(0) .. utime(11), stime(12) at USER_HZ=100
    let Some(idx) = raw.rfind(')') else {
        return 0;
    };
    let rest: Vec<&str> = raw[idx + 1..].split_whitespace().collect();
    if rest.len() < 13 {
        return 0;
    }
    let utime: u64 = rest[11].parse().unwrap_or(0);
    let stime: u64 = rest[12].parse().unwrap_or(0);
    utime.saturating_add(stime).saturating_mul(10)
}

pub fn read_thread_cpu_time_ms() -> u64 {
    std::fs::read_to_string(Path::new("/proc/thread-self/stat"))
        .ok()
        .map(|s| parse_thread_cpu_time_ms(&s))
        .unwrap_or(0)
}

/// Parses POSIX `df -PB1` output into GiB metrics and clamped integer usage percent.
pub fn parse_df_output(stdout: &str) -> Option<DfStat> {
    for line in stdout.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 6 {
            continue;
        }
        let total_b: f64 = cols[1].parse().ok()?;
        let used_b: f64 = cols[2].parse().ok()?;
        let avail_b: f64 = cols[3].parse().ok()?;
        let pct_raw: u16 = cols[4].trim_end_matches('%').parse().ok()?;
        let used_pct = pct_raw.min(100) as u8;

        return Some(DfStat {
            filesystem: cols[0].to_string(),
            mount: cols[5..].join(" "),
            total_gib: round1(total_b / BYTES_PER_GIB),
            used_gib: round1(used_b / BYTES_PER_GIB),
            avail_gib: round1(avail_b / BYTES_PER_GIB),
            used_pct,
        });
    }
    None
}

pub fn strip_service_suffix(unit: &str) -> &str {
    unit.trim().trim_end_matches(".service")
}

/// Validates a systemd unit identifier so flags (leading `-`), path traversal,
/// or shell metacharacters can never cross local or SSH boundaries.
pub fn is_valid_unit_name(unit: &str) -> bool {
    let bytes = unit.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphanumeric() || first == b'_' || first == b'@') {
        return false;
    }
    unit.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
}

/// Validates an SSH destination (`user@host` or `host`) so leading `-` flags,
/// whitespace, or shell/control characters can never trigger SSH option injection.
pub fn validate_ssh_target(target: &str) -> Result<&str> {
    if target.is_empty() || target.len() > 255 {
        bail!("SSH target must be 1..=255 bytes");
    }
    if target.starts_with('-') {
        bail!("SSH target must not start with '-'");
    }
    let host_part = match target.split_once('@') {
        Some((u, h)) => {
            if u.is_empty() || u.starts_with('-') {
                bail!("invalid SSH user in target '{target}'");
            }
            if !u
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                bail!("invalid characters in SSH user '{u}'");
            }
            h
        }
        None => target,
    };
    if host_part.is_empty() || host_part.starts_with('-') {
        bail!("invalid SSH host in target '{target}'");
    }
    if !host_part
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
    {
        bail!("invalid characters in SSH host '{host_part}'");
    }
    Ok(target)
}

pub fn is_noise_service(unit_name: &str) -> bool {
    let clean = strip_service_suffix(unit_name);
    clean.is_empty()
        || SYSTEM_NOISE_UNIT_PREFIXES
            .iter()
            .any(|prefix| clean.starts_with(prefix))
}

pub fn extract_business_services<'a>(
    raw_units: impl IntoIterator<Item = &'a str>,
    limit: usize,
) -> Vec<String> {
    raw_units
        .into_iter()
        .map(strip_service_suffix)
        .filter(|name| !is_noise_service(name))
        .map(String::from)
        .take(limit)
        .collect()
}

pub fn parse_running_services(systemctl_stdout: &str) -> Vec<String> {
    extract_business_services(
        systemctl_stdout
            .lines()
            .filter_map(|line| line.split_whitespace().next()),
        MAX_REPORTED_SERVICES,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_uses_available_and_falls_back_cleanly() {
        let modern = "\
MemTotal:         469504 kB
MemFree:           61440 kB
MemAvailable:     284672 kB
Buffers:           20480 kB
Cached:           180224 kB
SwapTotal:       1048576 kB
SwapFree:         786432 kB
";
        let m = parse_meminfo(modern);
        assert_eq!(m.mem_total_mib, 458);
        assert_eq!(m.mem_available_mib, 278);
        assert_eq!(m.mem_used_mib, 180);
        assert_eq!(m.swap_total_mib, 1024);
        assert_eq!(m.swap_used_mib, 256);

        let legacy_no_avail = "\
MemTotal:        1048576 kB
MemFree:          262144 kB
Buffers:          131072 kB
Cached:           131072 kB
";
        let fallback = parse_meminfo(legacy_no_avail);
        assert_eq!(fallback.mem_total_mib, 1024);
        assert_eq!(fallback.mem_available_mib, 512);
        assert_eq!(fallback.mem_used_mib, 512);
    }

    #[test]
    fn cpu_pcts_separate_user_system_steal_and_idle() {
        let prev = CpuSample {
            user: 100,
            nice: 20,
            system: 50,
            idle: 700,
            iowait: 30,
            irq: 10,
            softirq: 10,
            steal: 80,
        };
        let curr = CpuSample {
            user: 150,
            nice: 30,
            system: 70,
            idle: 760,
            iowait: 40,
            irq: 15,
            softirq: 15,
            steal: 120,
        };
        // delta total = 50 + 10 + 20 + 60 + 10 + 5 + 5 + 40 = 200
        let (user, sys, steal, idle) = compute_cpu_pcts(prev, curr);
        assert_eq!(user, 30.0); // 60 / 200
        assert_eq!(sys, 15.0); // 30 / 200
        assert_eq!(steal, 20.0); // 40 / 200
        assert_eq!(idle, 35.0); // 70 / 200
    }

    #[test]
    fn parses_df_posix_output_and_clamps_pct() {
        let raw = "\
Filesystem     1048576-blocks        Used   Available Capacity Mounted on
/dev/vda1         42949672960 23622320128 17179869184      58% /data/my volume
";
        let df = parse_df_output(raw).unwrap();
        assert_eq!(df.filesystem, "/dev/vda1");
        assert_eq!(df.mount, "/data/my volume");
        assert_eq!(df.total_gib, 40.0);
        assert_eq!(df.used_gib, 22.0);
        assert_eq!(df.avail_gib, 16.0);
        assert_eq!(df.used_pct, 58);
    }

    #[test]
    fn filters_systemd_noise_and_validates_unit_names() {
        let sample = "\
  systemd-journald.service loaded active running Journal Service
  tailscaled.service       loaded active running Tailscale node agent
  sing-box.service         loaded active running sing-box proxy
  postgresql@16-main.service loaded active running PostgreSQL Cluster
";
        let units = parse_running_services(sample);
        assert_eq!(units, vec!["sing-box", "postgresql@16-main"]);

        assert!(is_valid_unit_name("postgresql@16-main.service"));
        assert!(is_valid_unit_name("cloud-keepalive"));
        assert!(!is_valid_unit_name(""));
        assert!(!is_valid_unit_name("-f"));
        assert!(!is_valid_unit_name("--user"));
        assert!(!is_valid_unit_name("../etc/passwd"));
        assert!(!is_valid_unit_name("ssh;id"));
    }

    #[test]
    fn parses_thread_stat_with_parens_in_comm_and_formats_uptime() {
        let stat = "4242 (tokio (worker)) R 1 1 1 0 -1 4194304 0 0 0 0 15 6 0 0 20 0 4 0 100 0 0";
        assert_eq!(parse_thread_cpu_time_ms(stat), 210);
        assert_eq!(format_uptime(59), "0h 0m");
        assert_eq!(format_uptime(3_661), "1h 1m");
        assert_eq!(format_uptime(90_061), "1d 1h");
    }
}
