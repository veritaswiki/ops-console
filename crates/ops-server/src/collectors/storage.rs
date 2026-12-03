use crate::exec::run_cmd;
use ops_core::config::StorageConfig;
use ops_core::model::{DockerDiskSummary, MountUsage, Severity, StorageCandidate, StorageReport};
use std::path::Path;
use std::time::SystemTime;

pub async fn collect_storage(cfg: &StorageConfig) -> StorageReport {
    let mut mounts = Vec::new();
    for mnt in &cfg.mounts {
        if let Some(m) = inspect_mount(mnt, cfg.warn_pct, cfg.critical_pct).await {
            mounts.push(m);
        }
    }

    let docker = collect_docker_summary().await;
    let backup_freshness_hours = cfg
        .backup_dir
        .as_deref()
        .and_then(check_backup_freshness_hours);

    let mut candidates = Vec::new();
    for rule in &cfg.audit_paths {
        if !rule.path.exists() {
            continue;
        }
        let protected = cfg
            .protected_paths
            .iter()
            .any(|p| rule.path.starts_with(p) || p.starts_with(&rule.path));
        let size_mib = dir_size_mib(&rule.path).await;
        if size_mib > 0 {
            candidates.push(StorageCandidate {
                tier: if protected {
                    "C".to_string()
                } else {
                    rule.tier.clone()
                },
                path: rule.path.to_string_lossy().into_owned(),
                size_mib,
                reason: rule.reason.clone(),
                protected,
            });
        }
    }
    candidates.sort_by(|a, b| a.tier.cmp(&b.tier).then(b.size_mib.cmp(&a.size_mib)));

    StorageReport {
        mounts,
        docker,
        candidates,
        backup_freshness_hours,
    }
}

async fn inspect_mount(mnt: &str, warn_pct: u8, crit_pct: u8) -> Option<MountUsage> {
    let out = run_cmd("df", &["-PB1", mnt], None, 4).await.ok()?;
    if out.status_code != 0 {
        return None;
    }
    let line = out.stdout.lines().nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    if cols.len() < 6 {
        return None;
    }
    let total_b: f64 = cols[1].parse().ok()?;
    let used_b: f64 = cols[2].parse().ok()?;
    let avail_b: f64 = cols[3].parse().ok()?;
    let used_pct: u8 = cols[4].trim_end_matches('%').parse().ok()?;
    let severity = if used_pct >= crit_pct {
        Severity::Critical
    } else if used_pct >= warn_pct {
        Severity::Warn
    } else {
        Severity::Ok
    };

    Some(MountUsage {
        mount: cols[5].to_string(),
        filesystem: cols[0].to_string(),
        total_gib: round1(total_b / 1_073_741_824.0),
        used_gib: round1(used_b / 1_073_741_824.0),
        avail_gib: round1(avail_b / 1_073_741_824.0),
        used_pct,
        severity,
    })
}

async fn collect_docker_summary() -> Option<DockerDiskSummary> {
    let (ps_run, ps_all, df_out) = tokio::join!(
        run_cmd("docker", &["ps", "-q"], None, 4),
        run_cmd("docker", &["ps", "-aq"], None, 4),
        run_cmd("docker", &["system", "df", "--format", "{{.Type}}|{{.Size}}|{{.Reclaimable}}"], None, 5),
    );
    let df_out = df_out.ok()?;
    if df_out.status_code != 0 {
        return None;
    }
    let running = ps_run
        .ok()
        .map(|o| o.stdout.lines().filter(|l| !l.trim().is_empty()).count() as u32)
        .unwrap_or(0);
    let total = ps_all
        .ok()
        .map(|o| o.stdout.lines().filter(|l| !l.trim().is_empty()).count() as u32)
        .unwrap_or(0);

    let mut images_size = "0B".to_string();
    let mut volumes_size = "0B".to_string();
    let mut reclaimable_parts = Vec::new();

    for line in df_out.stdout.lines() {
        let cols: Vec<&str> = line.split('|').collect();
        if cols.len() >= 3 {
            match cols[0] {
                "Images" => {
                    images_size = cols[1].to_string();
                    if !cols[2].starts_with("0B") {
                        reclaimable_parts.push(format!("images {}", cols[2]));
                    }
                }
                "Local Volumes" => {
                    volumes_size = cols[1].to_string();
                    if !cols[2].starts_with("0B") {
                        reclaimable_parts.push(format!("volumes {}", cols[2]));
                    }
                }
                "Containers" => {
                    if !cols[2].starts_with("0B") {
                        reclaimable_parts.push(format!("containers {}", cols[2]));
                    }
                }
                _ => {}
            }
        }
    }

    Some(DockerDiskSummary {
        running_containers: running,
        total_containers: total,
        images_size,
        volumes_size,
        reclaimable_hint: if reclaimable_parts.is_empty() {
            "0B".to_string()
        } else {
            reclaimable_parts.join(", ")
        },
    })
}

async fn dir_size_mib(path: &Path) -> u64 {
    let p_str = path.to_string_lossy().into_owned();
    let Ok(out) = run_cmd("du", &["-sm", &p_str], None, 5).await else {
        return 0;
    };
    out.stdout
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
}

fn check_backup_freshness_hours(dir: &Path) -> Option<f64> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut newest: Option<SystemTime> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let marker = path.join("SUCCESS");
            let meta = std::fs::metadata(&marker)
                .or_else(|_| std::fs::metadata(&path))
                .ok();
            if let Some(modified) = meta.and_then(|m| m.modified().ok()) {
                newest = Some(match newest {
                    Some(prev) if prev > modified => prev,
                    _ => modified,
                });
            }
        }
    }
    let newest = newest?;
    let age_secs = SystemTime::now().duration_since(newest).ok()?.as_secs_f64();
    Some(round1(age_secs / 3600.0))
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
