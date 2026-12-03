use crate::exec::run_cmd;
use ops_core::config::KeepaliveConfig;
use ops_core::model::{KeepaliveReport, SpinProbeResult};

pub async fn collect_keepalive(
    cfg: &KeepaliveConfig,
    local_steal_pct: f64,
    last_spin: Option<SpinProbeResult>,
) -> KeepaliveReport {
    let throttled_suspected = local_steal_pct >= cfg.steal_warn_pct
        || last_spin.as_ref().is_some_and(|s| s.throttled);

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

    let port_str = cfg.ssh_port.to_string();
    let mut args = vec![
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=4",
        "-o",
        "StrictHostKeyChecking=yes",
        "-p",
        port_str.as_str(),
    ];
    let key_str = cfg
        .ssh_key
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    if let Some(ref k) = key_str {
        args.push("-i");
        args.push(k.as_str());
    }
    args.push(target);

    // Fixed, validated remote command (service name restricted to [a-zA-Z0-9._@-])
    let safe_svc: String = cfg
        .remote_service
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
        .collect();
    let remote_cmd = format!(
        "st=$(systemctl is-active '{safe_svc}' 2>/dev/null || echo unknown); \
         cnt=$(journalctl -u '{safe_svc}' --since '7 days ago' --no-pager 2>/dev/null | grep -cE '远程解限|Level 2|unthrottl' || true); \
         printf '%s|%s\\n' \"$st\" \"$cnt\""
    );
    args.push(&remote_cmd);

    let (remote_active, status_text, recent_triggers) =
        match run_cmd("ssh", &args, None, 6).await {
            Ok(out) if out.status_code == 0 => {
                let line = out.stdout.trim();
                let mut parts = line.split('|');
                let st = parts.next().unwrap_or("unknown").trim().to_string();
                let cnt = parts
                    .next()
                    .and_then(|v| v.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                (st == "active", st, cnt)
            }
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
        remote_service: Some(safe_svc),
        remote_active,
        status_text,
        recent_triggers,
        local_steal_pct,
        throttled_suspected,
        last_spin_probe: last_spin,
    }
}
