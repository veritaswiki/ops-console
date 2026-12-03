use anyhow::{Result, bail};
use ops_core::config::OpsConfig;
use ops_core::exec::run_cmd;
use ops_core::model::LogScope;
use ops_core::redact::redact_text;
use std::collections::HashMap;

pub async fn fetch_unit_logs(
    cfg: &OpsConfig,
    unit: &str,
    scope: LogScope,
    lines: usize,
) -> Result<Vec<String>> {
    if !cfg.is_unit_allowed(unit) {
        bail!("unit '{unit}' is not in allowed_units");
    }
    let count = lines.clamp(10, 500).to_string();
    let mut args = vec!["--no-pager", "-n", &count, "-u", unit];
    let mut env_map = HashMap::new();
    let envs = if scope == LogScope::User {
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
