use futures_util::future::join_all;
use ops_core::config::{AuditPathRule, StorageConfig};
use ops_core::exec::run_cmd;
use ops_core::model::{
    DockerDiskSummary, MountUsage, Severity, StorageCandidate, StorageReport, StorageTier,
};
use ops_core::telemetry::{parse_df_output, round1};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub async fn collect_storage(cfg: &StorageConfig) -> StorageReport {
    let mount_futs = cfg
        .mounts
        .iter()
        .map(|mnt| inspect_mount(mnt, cfg.warn_pct, cfg.critical_pct));
    let candidate_futs = cfg
        .audit_paths
        .iter()
        .map(|rule| inspect_candidate(rule, &cfg.protected_paths));

    let (mount_results, docker, candidate_results) = tokio::join!(
        join_all(mount_futs),
        collect_docker_summary(),
        join_all(candidate_futs),
    );

    let mounts = mount_results.into_iter().flatten().collect();
    let mut candidates: Vec<StorageCandidate> = candidate_results.into_iter().flatten().collect();
    candidates.sort_by(|a, b| a.tier.cmp(&b.tier).then(b.size_mib.cmp(&a.size_mib)));

    let backup_freshness_hours = cfg
        .backup_dir
        .as_deref()
        .and_then(check_backup_freshness_hours);

    StorageReport {
        mounts,
        docker,
        candidates,
        backup_freshness_hours,
    }
}

pub fn is_path_protected(candidate: &Path, protected_paths: &[PathBuf]) -> bool {
    protected_paths
        .iter()
        .any(|p| candidate.starts_with(p) || p.starts_with(candidate))
}

async fn inspect_candidate(
    rule: &AuditPathRule,
    protected_paths: &[PathBuf],
) -> Option<StorageCandidate> {
    if !rule.path.exists() {
        return None;
    }
    let protected = is_path_protected(&rule.path, protected_paths);
    let size_mib = dir_size_mib(&rule.path).await;
    if size_mib == 0 {
        return None;
    }
    Some(StorageCandidate {
        tier: if protected { StorageTier::C } else { rule.tier },
        path: rule.path.to_string_lossy().into_owned(),
        size_mib,
        reason: rule.reason.clone(),
        protected,
    })
}

pub fn classify_mount_severity(used_pct: u8, warn_pct: u8, crit_pct: u8) -> Severity {
    if used_pct >= crit_pct {
        Severity::Critical
    } else if used_pct >= warn_pct {
        Severity::Warn
    } else {
        Severity::Ok
    }
}

async fn inspect_mount(mnt: &str, warn_pct: u8, crit_pct: u8) -> Option<MountUsage> {
    let out = run_cmd("df", &["-PB1", mnt], None, 4).await.ok()?;
    if out.status_code != 0 {
        return None;
    }
    let df = parse_df_output(&out.stdout)?;
    Some(MountUsage {
        mount: df.mount,
        filesystem: df.filesystem,
        total_gib: df.total_gib,
        used_gib: df.used_gib,
        avail_gib: df.avail_gib,
        used_pct: df.used_pct,
        severity: classify_mount_severity(df.used_pct, warn_pct, crit_pct),
    })
}

async fn collect_docker_summary() -> Option<DockerDiskSummary> {
    let (ps_run, ps_all, df_out) = tokio::join!(
        run_cmd("docker", &["ps", "-q"], None, 4),
        run_cmd("docker", &["ps", "-aq"], None, 4),
        run_cmd(
            "docker",
            &[
                "system",
                "df",
                "--format",
                "{{.Type}}|{{.Size}}|{{.Reclaimable}}"
            ],
            None,
            5
        ),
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

    Some(parse_docker_df(&df_out.stdout, running, total))
}

fn parse_docker_df(stdout: &str, running: u32, total: u32) -> DockerDiskSummary {
    let mut images_size = "0B".to_string();
    let mut volumes_size = "0B".to_string();
    let mut reclaimable_parts = Vec::new();

    for line in stdout.lines() {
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
                "Containers" if !cols[2].starts_with("0B") => {
                    reclaimable_parts.push(format!("containers {}", cols[2]));
                }
                _ => {}
            }
        }
    }

    DockerDiskSummary {
        running_containers: running,
        total_containers: total,
        images_size,
        volumes_size,
        reclaimable_hint: if reclaimable_parts.is_empty() {
            "0B".to_string()
        } else {
            reclaimable_parts.join(", ")
        },
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_both_descendants_and_ancestors_of_protected_paths() {
        let protected = vec![PathBuf::from("/data/primary-repo")];
        assert!(is_path_protected(
            Path::new("/data/primary-repo"),
            &protected
        ));
        assert!(is_path_protected(
            Path::new("/data/primary-repo/subdir"),
            &protected
        ));
        // Deleting `/data` would also destroy `/data/primary-repo`
        assert!(is_path_protected(Path::new("/data"), &protected));
        assert!(!is_path_protected(
            Path::new("/data/cargo-target"),
            &protected
        ));
    }

    #[test]
    fn classifies_mount_thresholds_and_docker_reclaimable() {
        assert_eq!(classify_mount_severity(79, 80, 90), Severity::Ok);
        assert_eq!(classify_mount_severity(80, 80, 90), Severity::Warn);
        assert_eq!(classify_mount_severity(90, 80, 90), Severity::Critical);

        let df = "Images|4.2GB|1.1GB (26%)\nContainers|120MB|0B\nLocal Volumes|800MB|200MB (25%)\n";
        let summary = parse_docker_df(df, 3, 5);
        assert_eq!(summary.running_containers, 3);
        assert_eq!(summary.total_containers, 5);
        assert_eq!(summary.images_size, "4.2GB");
        assert_eq!(summary.volumes_size, "800MB");
        assert_eq!(
            summary.reclaimable_hint,
            "images 1.1GB (26%), volumes 200MB (25%)"
        );
    }
}
