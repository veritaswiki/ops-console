use chrono::Utc;
use ops_core::model::{HostMetrics, SpinProbeResult};
use ops_core::telemetry::{
    CpuSample, compute_cpu_pcts, read_cpu_cores, read_hostname, read_loadavg, read_meminfo,
    read_proc_stat_cpu, read_thread_cpu_time_ms, read_uptime_secs, round1,
};
use std::time::{Duration, Instant};

pub fn collect_host_metrics(prev_cpu: Option<CpuSample>) -> (HostMetrics, Option<CpuSample>) {
    let curr_cpu = read_proc_stat_cpu("cpu");
    let (cpu_user_pct, cpu_system_pct, cpu_steal_pct, cpu_idle_pct) = match (prev_cpu, curr_cpu) {
        (Some(p), Some(c)) => compute_cpu_pcts(p, c),
        _ => (0.0, 0.0, 0.0, 100.0),
    };

    let hostname = read_hostname("localhost");
    let uptime_secs = read_uptime_secs();
    let cpu_cores = read_cpu_cores();
    let (load_1m, load_5m, load_15m) = read_loadavg();
    let mem = read_meminfo();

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
            mem_total_mib: mem.mem_total_mib,
            mem_used_mib: mem.mem_used_mib,
            mem_available_mib: mem.mem_available_mib,
            swap_total_mib: mem.swap_total_mib,
            swap_used_mib: mem.swap_used_mib,
        },
        curr_cpu,
    )
}

/// Read-only 1-second single-thread CPU spin probe to detect hypervisor CFS throttling
/// (e.g. 20% CPU cap where 1s wall time only yields ~200ms CPU time or elevated steal%).
pub async fn run_spin_probe(cpu_id: usize, steal_warn_pct: f64) -> SpinProbeResult {
    tokio::task::spawn_blocking(move || {
        let before = read_proc_stat_cpu("cpu");
        let wall_start = Instant::now();
        let cpu_start = read_thread_cpu_time_ms();

        let mut acc: u64 = 0;
        while wall_start.elapsed() < Duration::from_millis(1000) {
            for i in 0..10_000u64 {
                acc = acc.wrapping_add(i.wrapping_mul(31));
            }
            std::hint::black_box(acc);
        }

        let wall_ms = wall_start.elapsed().as_millis().max(1) as u64;
        let cpu_ms = read_thread_cpu_time_ms().saturating_sub(cpu_start);
        let after = read_proc_stat_cpu("cpu");
        let steal_pct = match (before, after) {
            (Some(b), Some(a)) => compute_cpu_pcts(b, a).2,
            _ => 0.0,
        };
        let ratio_pct = round1((cpu_ms as f64 / wall_ms as f64) * 100.0).min(100.0);
        let throttled = ratio_pct < 55.0 || steal_pct >= steal_warn_pct;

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
