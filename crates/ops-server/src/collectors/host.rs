use chrono::Utc;
use ops_core::model::{HostMetrics, SpinProbeResult};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, Default)]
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
    pub fn total(&self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }
}

pub fn read_proc_stat_cpu(prefix: &str) -> Option<CpuSample> {
    let raw = std::fs::read_to_string("/proc/stat").ok()?;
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

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn collect_host_metrics(prev_cpu: Option<CpuSample>) -> (HostMetrics, Option<CpuSample>) {
    let curr_cpu = read_proc_stat_cpu("cpu");
    let (cpu_user_pct, cpu_system_pct, cpu_steal_pct, cpu_idle_pct) = match (prev_cpu, curr_cpu) {
        (Some(p), Some(c)) => compute_cpu_pcts(p, c),
        _ => (0.0, 0.0, 0.0, 100.0),
    };

    let hostname = std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "localhost".to_string());

    let uptime_secs = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse::<f64>().ok()))
        .map(|f| f as u64)
        .unwrap_or(0);

    let cpu_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let (load_1m, load_5m, load_15m) = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .map(|s| {
            let mut it = s.split_whitespace();
            (
                it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
                it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
                it.next().and_then(|v| v.parse().ok()).unwrap_or(0.0),
            )
        })
        .unwrap_or((0.0, 0.0, 0.0));

    let (mem_total_mib, mem_available_mib, swap_total_mib, swap_free_mib) = parse_meminfo();
    let mem_used_mib = mem_total_mib.saturating_sub(mem_available_mib);
    let swap_used_mib = swap_total_mib.saturating_sub(swap_free_mib);

    (
        HostMetrics {
            hostname,
            uptime_secs,
            cpu_cores,
            load_1m,
            load_5m,
            load_15m,
            cpu_user_pct,
            cpu_system_pct,
            cpu_steal_pct,
            cpu_idle_pct,
            mem_total_mib,
            mem_used_mib,
            mem_available_mib,
            swap_total_mib,
            swap_used_mib,
        },
        curr_cpu,
    )
}

fn parse_meminfo() -> (u64, u64, u64, u64) {
    let raw = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut mem_total = 0u64;
    let mut mem_avail = 0u64;
    let mut swap_total = 0u64;
    let mut swap_free = 0u64;
    for line in raw.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let val = parts.next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        match key {
            "MemTotal:" => mem_total = val,
            "MemAvailable:" => mem_avail = val,
            "SwapTotal:" => swap_total = val,
            "SwapFree:" => swap_free = val,
            _ => {}
        }
    }
    (
        mem_total / 1024,
        mem_avail / 1024,
        swap_total / 1024,
        swap_free / 1024,
    )
}

/// Read-only 1-second single-thread CPU spin probe to detect hypervisor CFS throttling
/// (e.g. 20% CPU cap where 1s wall time only yields ~200ms CPU time and ~80% steal).
pub async fn run_spin_probe(cpu_id: usize) -> SpinProbeResult {
    tokio::task::spawn_blocking(move || {
        let before = read_proc_stat_cpu("cpu");
        let wall_start = Instant::now();
        let cpu_start = thread_cpu_time_ms();

        let mut acc: u64 = 0;
        while wall_start.elapsed() < Duration::from_millis(1000) {
            for i in 0..10_000u64 {
                acc = acc.wrapping_add(i.wrapping_mul(31));
            }
            std::hint::black_box(acc);
        }

        let wall_ms = wall_start.elapsed().as_millis().max(1) as u64;
        let cpu_ms = thread_cpu_time_ms().saturating_sub(cpu_start);
        let after = read_proc_stat_cpu("cpu");
        let steal_pct = match (before, after) {
            (Some(b), Some(a)) => compute_cpu_pcts(b, a).2,
            _ => 0.0,
        };
        let ratio_pct = round1((cpu_ms as f64 / wall_ms as f64) * 100.0).min(100.0);
        let throttled = ratio_pct < 55.0 || steal_pct >= 35.0;

        SpinProbeResult {
            cpu_id,
            wall_ms,
            cpu_ms,
            ratio_pct,
            steal_pct,
            throttled,
            checked_at: Utc::now(),
        }
    })
    .await
    .unwrap_or_else(|_| SpinProbeResult {
        cpu_id,
        wall_ms: 1000,
        cpu_ms: 0,
        ratio_pct: 0.0,
        steal_pct: 0.0,
        throttled: false,
        checked_at: Utc::now(),
    })
}

fn thread_cpu_time_ms() -> u64 {
    // Read /proc/thread-self/stat utime + stime (fields 14 & 15 in clock ticks, typically 100Hz)
    let Ok(raw) = std::fs::read_to_string("/proc/thread-self/stat") else {
        return 0;
    };
    let Some(idx) = raw.rfind(')') else {
        return 0;
    };
    let rest: Vec<&str> = raw[idx + 1..].split_whitespace().collect();
    if rest.len() < 13 {
        return 0;
    }
    let utime: u64 = rest[11].parse().unwrap_or(0);
    let stime: u64 = rest[12].parse().unwrap_or(0);
    // Linux USER_HZ is 100 -> 10ms per tick
    (utime + stime) * 10
}
