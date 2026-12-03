use crate::exec::run_cmd;
use anyhow::{Result, bail};
use ops_core::config::OpsConfig;
use ops_core::redact::redact_text;
use std::collections::HashMap;

pub fn is_unit_allowed(cfg: &OpsConfig, unit: &str) -> bool {
    if unit.is_empty()
        || !unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '@'))
    {
        return false;
    }
    let clean = unit.trim_end_matches(".service");
    cfg.logs
        .allowed_units
        .iter()
        .chain(cfg.local.system_units.iter())
        .chain(cfg.local.user_units.iter())
        .any(|u| u.trim_end_matches(".service") == clean)
}

pub async fn fetch_unit_logs(
    cfg: &OpsConfig,
    unit: &str,
    scope: &str,
    lines: usize,
) -> Result<Vec<String>> {
    if !is_unit_allowed(cfg, unit) {
        bail!("unit '{unit}' is not in allowed_units");
    }
    let count = lines.clamp(10, 500).to_string();
    let mut args = vec!["--no-pager", "-n", &count, "-u", unit];
    let mut env_map = HashMap::new();
    let envs = if scope == "user" {
        args.insert(0, "--user");
        env_map.insert(
            "XDG_RUNTIME_DIR".to_string(),
            cfg.local.xdg_runtime_dir.clone(),
        );
        Some(&env_map)
    } else {
        None
    };

    let out = run_cmd("journalctl", &args, envs, 5).await?;
    Ok(out.stdout.lines().map(redact_text).collect())
}
