use ops_core::config::KeepaliveConfig;
use ops_core::exec::{SshCommandSpec, SshHostKeyPolicy, run_ssh};
use ops_core::model::{KeepaliveReport, SpinProbeResult};
use ops_core::telemetry::is_valid_unit_name;

pub async fn collect_keepalive(
    cfg: &KeepaliveConfig,
    local_steal_pct: f64,
    last_spin: Option<SpinProbeResult>,
) -> KeepaliveReport {
    let throttled_suspected =
        local_steal_pct >= cfg.steal_warn_pct || last_spin.as_ref().is_some_and(|s| s.throttled);

    if !cfg.enabled {
        return KeepaliveReport {
            enabled: false,
            remote_host: None,
            remote_service: None,
            remote_active: false,
            status_text: "disabled".to_string(),
            recent_triggers: 0,
            local_steal_pct,
            throttled_suspected,
            last_spin_probe: last_spin,
        };
    }

    let Some(target) = cfg.ssh_target.as_deref() else {
        return KeepaliveReport {
            enabled: true,
            remote_host: None,
            remote_service: Some(cfg.remote_service.clone()),
            remote_active: false,
            status_text: "ssh_target not configured".to_string(),
            recent_triggers: 0,
            local_steal_pct,
            throttled_suspected,
            last_spin_probe: last_spin,
        };
    };

    if !is_valid_unit_name(&cfg.remote_service) {
        return KeepaliveReport {
            enabled: true,
            remote_host: Some(target.to_string()),
            remote_service: Some(cfg.remote_service.clone()),
            remote_active: false,
            status_text: "invalid remote_service name".to_string(),
            recent_triggers: 0,
            local_steal_pct,
            throttled_suspected,
            last_spin_probe: last_spin,
        };
    }

    let svc = &cfg.remote_service;
    let remote_cmd = format!(
        "st=$(systemctl is-active '{svc}' 2>/dev/null || echo unknown); \
         cnt=$(journalctl -u '{svc}' --since '7 days ago' --no-pager 2>/dev/null | grep -cE '远程解限|Level 2|unthrottl' || true); \
         printf '%s|%s\\n' \"$st\" \"$cnt\""
    );

    let spec = SshCommandSpec {
        target,
        port: cfg.ssh_port,
        identity_file: cfg.ssh_key.as_deref(),
        connect_timeout_secs: 4,
        total_timeout_secs: 6,
        host_key_policy: SshHostKeyPolicy::Strict,
        remote_command: &remote_cmd,
    };

    let (remote_active, status_text, recent_triggers) = match run_ssh(&spec).await {
        Ok(out) if out.status_code == 0 => parse_keepalive_stdout(&out.stdout),
        Ok(out) => (
            false,
            format!(
                "ssh exit {}: {}",
                out.status_code,
                out.stderr.lines().next().unwrap_or("error")
            ),
            0,
        ),
        Err(err) => (false, format!("unreachable: {err}"), 0),
    };

    KeepaliveReport {
        enabled: true,
        remote_host: Some(target.to_string()),
        remote_service: Some(svc.clone()),
        remote_active,
        status_text,
        recent_triggers,
        local_steal_pct,
        throttled_suspected,
        last_spin_probe: last_spin,
    }
}

fn parse_keepalive_stdout(stdout: &str) -> (bool, String, u32) {
    let line = stdout.trim();
    let mut parts = line.split('|');
    let st = parts.next().unwrap_or("unknown").trim().to_string();
    let cnt = parts
        .next()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .unwrap_or(0);
    (st == "active", st, cnt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_keepalive_remote_status_and_trigger_count() {
        assert_eq!(
            parse_keepalive_stdout("active|3\n"),
            (true, "active".to_string(), 3)
        );
        assert_eq!(
            parse_keepalive_stdout("inactive|0"),
            (false, "inactive".to_string(), 0)
        );
    }
}
