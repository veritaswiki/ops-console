use futures_util::future::join_all;
use ops_core::config::{HttpProbeTarget, LocalConfig};
use ops_core::exec::run_cmd;
use ops_core::model::{ServiceScope, ServiceStatus, ServicesReport};
use ops_core::telemetry::{BYTES_PER_MIB, round1, strip_service_suffix};
use std::collections::HashMap;
use std::time::{Duration, Instant};

pub async fn collect_services(cfg: &LocalConfig, client: &reqwest::Client) -> ServicesReport {
    let mut user_env = HashMap::new();
    user_env.insert("XDG_RUNTIME_DIR".to_string(), cfg.xdg_runtime_dir.clone());

    let sys_futs = cfg
        .system_units
        .iter()
        .map(|unit| inspect_systemd_unit(unit, false, None));
    let usr_futs = cfg
        .user_units
        .iter()
        .map(|unit| inspect_systemd_unit(unit, true, Some(&user_env)));
    let http_futs = cfg
        .http_probes
        .iter()
        .map(|probe| inspect_http_probe(probe, client));

    let (failed_sys, failed_usr, sys_svcs, usr_svcs, http_svcs) = tokio::join!(
        list_failed_units(false, None),
        list_failed_units(true, Some(&user_env)),
        join_all(sys_futs),
        join_all(usr_futs),
        join_all(http_futs),
    );

    let mut services = Vec::with_capacity(sys_svcs.len() + usr_svcs.len() + http_svcs.len());
    services.extend(sys_svcs);
    services.extend(usr_svcs);
    services.extend(http_svcs);

    ServicesReport {
        failed_system_units: failed_sys,
        failed_user_units: failed_usr,
        services,
    }
}

async fn inspect_http_probe(probe: &HttpProbeTarget, client: &reqwest::Client) -> ServiceStatus {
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
            let ok = is_http_status_healthy(c, &probe.ok_codes);
            (ok, Some(c), format!("HTTP {c}"))
        }
        Err(err) => (false, None, format!("err: {}", err.without_url())),
    };
    ServiceStatus {
        name: probe.name.clone(),
        scope: ServiceScope::Http,
        active,
        state,
        memory_mib: None,
        http_url: Some(probe.url.clone()),
        http_code: code,
        latency_ms: Some(latency_ms),
    }
}

fn is_http_status_healthy(code: u16, ok_codes: &[u16]) -> bool {
    ok_codes.contains(&code) || (200..300).contains(&code)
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
    parse_failed_units(&out.stdout)
}

fn parse_failed_units(stdout: &str) -> Vec<String> {
    stdout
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

    let (state, mem_mib) = match run_cmd("systemctl", &args, envs, 4).await {
        Ok(out) => parse_systemd_show(&out.stdout),
        Err(_) => ("unknown".to_string(), None),
    };

    ServiceStatus {
        name: strip_service_suffix(unit).to_string(),
        scope: if user {
            ServiceScope::User
        } else {
            ServiceScope::System
        },
        active: state == "active",
        state,
        memory_mib: mem_mib,
        http_url: None,
        http_code: None,
        latency_ms: None,
    }
}

fn parse_systemd_show(stdout: &str) -> (String, Option<f64>) {
    let mut state = "unknown".to_string();
    let mut mem_mib = None;
    for line in stdout.lines() {
        if let Some(v) = line.strip_prefix("ActiveState=") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                state = trimmed.to_string();
            }
        } else if let Some(v) = line.strip_prefix("MemoryCurrent=")
            && let Ok(bytes) = v.trim().parse::<u64>()
            && bytes < u64::MAX / 2
        {
            mem_mib = Some(round1(bytes as f64 / BYTES_PER_MIB));
        }
    }
    (state, mem_mib)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_probe_accepts_2xx_and_configured_ok_codes() {
        assert!(is_http_status_healthy(200, &[200]));
        assert!(is_http_status_healthy(204, &[200]));
        assert!(is_http_status_healthy(401, &[200, 401]));
        assert!(!is_http_status_healthy(500, &[200, 401]));
    }

    #[test]
    fn parses_systemd_show_properties_and_ignores_unset_memory() {
        let active_raw = "ActiveState=active\nMemoryCurrent=26214400\n";
        assert_eq!(
            parse_systemd_show(active_raw),
            ("active".to_string(), Some(25.0))
        );

        let unset_mem_raw = format!("ActiveState=inactive\nMemoryCurrent={}\n", u64::MAX);
        assert_eq!(
            parse_systemd_show(&unset_mem_raw),
            ("inactive".to_string(), None)
        );
    }
}
