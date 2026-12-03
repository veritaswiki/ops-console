use crate::exec::run_cmd;
use ops_core::config::LocalConfig;
use ops_core::model::{ServiceStatus, ServicesReport};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub async fn collect_services(cfg: &LocalConfig, client: &reqwest::Client) -> ServicesReport {
    let mut user_env = HashMap::new();
    user_env.insert("XDG_RUNTIME_DIR".to_string(), cfg.xdg_runtime_dir.clone());

    let (failed_sys, failed_usr) = tokio::join!(
        list_failed_units(false, None),
        list_failed_units(true, Some(&user_env)),
    );

    let mut services = Vec::new();

    for unit in &cfg.system_units {
        services.push(inspect_systemd_unit(unit, false, None).await);
    }
    for unit in &cfg.user_units {
        services.push(inspect_systemd_unit(unit, true, Some(&user_env)).await);
    }

    for probe in &cfg.http_probes {
        let start = Instant::now();
        let res = client
            .get(&probe.url)
            .timeout(Duration::from_secs(4))
            .send()
            .await;
        let latency_ms = start.elapsed().as_millis() as u64;
        let (active, code, state) = match res {
            Ok(resp) => {
                let c = resp.status().as_u16();
                let ok = probe.ok_codes.contains(&c) || (200..300).contains(&c);
                (ok, Some(c), format!("HTTP {c}"))
            }
            Err(err) => (false, None, format!("err: {}", err.without_url())),
        };
        services.push(ServiceStatus {
            name: probe.name.clone(),
            scope: "http".to_string(),
            active,
            state,
            memory_mib: None,
            http_url: Some(probe.url.clone()),
            http_code: code,
            latency_ms: Some(latency_ms),
        });
    }

    ServicesReport {
        failed_system_units: failed_sys,
        failed_user_units: failed_usr,
        services,
    }
}

async fn list_failed_units(user: bool, envs: Option<&HashMap<String, String>>) -> Vec<String> {
    let args: Vec<&str> = if user {
        vec!["--user", "--failed", "--no-pager", "--no-legend", "--plain"]
    } else {
        vec!["--failed", "--no-pager", "--no-legend", "--plain"]
    };
    let Ok(out) = run_cmd("systemctl", &args, envs, 4).await else {
        return vec![];
    };
    out.stdout
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect()
}

async fn inspect_systemd_unit(
    unit: &str,
    user: bool,
    envs: Option<&HashMap<String, String>>,
) -> ServiceStatus {
    let args: Vec<&str> = if user {
        vec![
            "--user",
            "show",
            unit,
            "--property=ActiveState,MemoryCurrent",
        ]
    } else {
        vec!["show", unit, "--property=ActiveState,MemoryCurrent"]
    };

    let mut state = "unknown".to_string();
    let mut mem_mib = None;
    if let Ok(out) = run_cmd("systemctl", &args, envs, 4).await {
        for line in out.stdout.lines() {
            if let Some(v) = line.strip_prefix("ActiveState=") {
                state = v.trim().to_string();
            } else if let Some(v) = line.strip_prefix("MemoryCurrent=")
                && let Ok(bytes) = v.trim().parse::<u64>()
                && bytes < u64::MAX / 2
            {
                mem_mib = Some(((bytes as f64 / 1_048_576.0) * 10.0).round() / 10.0);
            }
        }
    }

    ServiceStatus {
        name: unit.trim_end_matches(".service").to_string(),
        scope: if user { "user" } else { "system" }.to_string(),
        active: state == "active",
        state,
        memory_mib: mem_mib,
        http_url: None,
        http_code: None,
        latency_ms: None,
    }
}
