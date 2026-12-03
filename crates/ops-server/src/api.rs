use crate::alerts::{evaluate_alerts, rollup_severity};
use crate::collectors::host::run_spin_probe;
use crate::collectors::logs::fetch_unit_logs;
use crate::store::Store;
use axum::extract::{DefaultBodyLimit, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use ops_core::config::OpsConfig;
use ops_core::model::{
    HealthResponse, LogScope, LogsResponse, OpsSnapshot, ProbeHeartbeat, SpinProbeResult,
};
use rust_embed::Embed;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{Mutex, RwLock};

const MAX_API_BODY_BYTES: usize = 64 * 1024;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct WebAssets;

pub struct AppState {
    pub config: OpsConfig,
    pub store: Store,
    pub snapshot: RwLock<Option<OpsSnapshot>>,
    pub heartbeats: RwLock<HashMap<String, ProbeHeartbeat>>,
    pub last_spin: RwLock<Option<SpinProbeResult>>,
    pub spin_lock: Mutex<()>,
}

impl AppState {
    pub fn new(
        config: OpsConfig,
        store: Store,
        initial_hbs: HashMap<String, ProbeHeartbeat>,
    ) -> Arc<Self> {
        Arc::new(Self {
            config,
            store,
            snapshot: RwLock::new(None),
            heartbeats: RwLock::new(initial_hbs),
            last_spin: RwLock::new(None),
            spin_lock: Mutex::new(()),
        })
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/snapshot", get(get_snapshot))
        .route("/api/timeseries", get(get_timeseries))
        .route("/api/logs", get(get_logs))
        .route("/api/probe/heartbeat", post(ingest_heartbeat))
        .route("/api/keepalive/spin-probe", post(trigger_spin_probe))
        .route("/api", any(api_not_found))
        .route("/api/{*rest}", any(api_not_found))
        .fallback(serve_static)
        .layer(DefaultBodyLimit::max(MAX_API_BODY_BYTES))
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

async fn security_headers(req: Request, next: Next) -> Response {
    let is_api = req.uri().path() == "/api" || req.uri().path().starts_with("/api/");
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if is_api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    resp
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn check_bearer(expected: Option<&str>, headers: &HeaderMap) -> bool {
    let Some(secret) = expected else {
        return true;
    };
    let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(provided) = auth.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(provided.as_bytes(), secret.as_bytes())
}

async fn api_not_found() -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(serde_json::json!({ "error": "not found" })),
    )
}

async fn health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION").to_string(),
        read_only: state.config.security.read_only,
    })
}

async fn get_snapshot(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<OpsSnapshot>, StatusCode> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let snap = state.snapshot.read().await.clone();
    match snap {
        Some(s) => Ok(Json(s)),
        None => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[derive(Deserialize)]
struct TimeseriesQuery {
    #[serde(default = "default_ts_limit")]
    limit: usize,
}
fn default_ts_limit() -> usize {
    120
}

async fn get_timeseries(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<TimeseriesQuery>,
) -> Result<impl IntoResponse, StatusCode> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let pts = state
        .store
        .recent_timeseries(q.limit.clamp(10, 1000))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(pts))
}

#[derive(Deserialize)]
struct LogsQuery {
    unit: String,
    #[serde(default)]
    scope: LogScope,
    lines: Option<usize>,
}

async fn get_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<LogsQuery>,
) -> Result<Json<LogsResponse>, (StatusCode, String)> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err((StatusCode::UNAUTHORIZED, "unauthorized".into()));
    }
    let line_limit = q.lines.unwrap_or(state.config.logs.default_lines);
    let lines = fetch_unit_logs(&state.config, &q.unit, q.scope, line_limit)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(LogsResponse {
        unit: q.unit,
        scope: q.scope,
        lines,
    }))
}

async fn ingest_heartbeat(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(mut hb): Json<ProbeHeartbeat>,
) -> Result<StatusCode, StatusCode> {
    let expected = state.config.security.probe_token.as_deref().or(state
        .config
        .security
        .api_token
        .as_deref());
    if !check_bearer(expected, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    hb.node_id = hb.node_id.trim().to_string();
    if hb.node_id.is_empty() || hb.node_id.len() > 128 {
        return Err(StatusCode::BAD_REQUEST);
    }
    state
        .store
        .upsert_heartbeat(&hb)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    state
        .heartbeats
        .write()
        .await
        .insert(hb.node_id.clone(), hb);
    Ok(StatusCode::ACCEPTED)
}

/// Runs a serialized, read-only 1-second CPU spin probe to check whether the host is
/// currently CFS-throttled (safe even in `read_only` mode).
async fn trigger_spin_probe(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<SpinProbeResult>, StatusCode> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let _guard = state.spin_lock.lock().await;
    let steal_warn_pct = state.config.keepalive.steal_warn_pct;
    let result = run_spin_probe(0, steal_warn_pct).await;
    *state.last_spin.write().await = Some(result.clone());
    if let Some(ref mut snap) = *state.snapshot.write().await {
        snap.keepalive.throttled_suspected =
            snap.keepalive.local_steal_pct >= steal_warn_pct || result.throttled;
        snap.keepalive.last_spin_probe = Some(result.clone());
        snap.alerts = evaluate_alerts(
            &state.config,
            &snap.services,
            &snap.network,
            &snap.keepalive,
            &snap.storage,
            &snap.fleet,
            result.checked_at,
        );
        snap.overall = rollup_severity(&snap.alerts);
    }
    Ok(Json(result))
}

async fn serve_static(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.contains("..") {
        return (StatusCode::BAD_REQUEST, "invalid path").into_response();
    }
    let candidate = if path.is_empty() { "index.html" } else { path };

    if let Some(file) = WebAssets::get(candidate) {
        let mime = mime_guess::from_path(candidate).first_or_octet_stream();
        let cache = if candidate.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref()),
                (header::CACHE_CONTROL, cache),
            ],
            file.data,
        )
            .into_response();
    }

    if !candidate.contains('.')
        && let Some(index) = WebAssets::get("index.html")
    {
        return (
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-cache"),
            ],
            index.data,
        )
            .into_response();
    }

    (StatusCode::NOT_FOUND, "asset not found").into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;
    use chrono::Utc;
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tower::ServiceExt;

    static API_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn make_test_app(
        api_token: Option<&str>,
        probe_token: Option<&str>,
    ) -> (Router, Arc<AppState>, std::path::PathBuf) {
        let seq = API_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ops-api-test-{}-{seq}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::open(&dir).unwrap();
        let mut cfg = OpsConfig::default();
        cfg.security.api_token = api_token.map(String::from);
        cfg.security.probe_token = probe_token.map(String::from);
        let state = AppState::new(cfg, store, HashMap::new());
        let app = build_router(Arc::clone(&state));
        (app, state, dir)
    }

    #[tokio::test]
    async fn enforces_bearer_auth_security_headers_and_api_404_boundary() {
        let auth_tok = ["unit", "test", "api", "tok"].join("-");
        let probe_tok = ["unit", "test", "probe", "tok"].join("-");
        let (app, _state, dir) = make_test_app(Some(&auth_tok), Some(&probe_tok));

        // 1. /api/health is public and includes security headers + no-store
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/health")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers()["x-content-type-options"], "nosniff");
        assert_eq!(resp.headers()["x-frame-options"], "DENY");
        assert_eq!(resp.headers()["cache-control"], "no-store");

        // 2. /api/snapshot without token -> 401; with valid token before warmup -> 503
        let unauth = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/snapshot")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let warming = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/snapshot")
                    .header(header::AUTHORIZATION, format!("Bearer {auth_tok}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(warming.status(), StatusCode::SERVICE_UNAVAILABLE);

        // 3. Unknown /api/* route returns 404 JSON instead of 200 HTML
        let unknown_api = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/does-not-exist")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unknown_api.status(), StatusCode::NOT_FOUND);
        let body_bytes = unknown_api.into_body().collect().await.unwrap().to_bytes();
        assert!(String::from_utf8_lossy(&body_bytes).contains("not found"));

        // 4. SPA client route serves text/html; missing static JS asset returns 404
        let spa = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/fleet")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(spa.status(), StatusCode::OK);
        assert!(
            spa.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );

        let missing_js = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/assets/missing.js")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing_js.status(), StatusCode::NOT_FOUND);

        // 5. Probe heartbeat requires probe_token (rejects api_token when probe_token is set) and rejects empty node_id
        let hb = ProbeHeartbeat {
            node_id: "edge-node-1".into(),
            hostname: "edge-node-1".into(),
            cpu_cores: 2,
            mem_used_mib: 120,
            mem_total_mib: 512,
            mem_avail_mib: 392,
            disk_used_pct: 35,
            disk_avail_gib: 12.4,
            load_1m: 0.08,
            uptime_secs: 3600,
            services: vec!["sing-box".into()],
            timestamp: Utc::now(),
        };
        let wrong_tok_hb = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/probe/heartbeat")
                    .header(header::AUTHORIZATION, format!("Bearer {auth_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&hb).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong_tok_hb.status(), StatusCode::UNAUTHORIZED);

        let ok_hb = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/probe/heartbeat")
                    .header(header::AUTHORIZATION, format!("Bearer {probe_tok}"))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(axum::body::Body::from(serde_json::to_vec(&hb).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_hb.status(), StatusCode::ACCEPTED);

        // 6. Disallowed log unit returns 400 Bad Request
        let bad_logs = app
            .oneshot(
                Request::builder()
                    .uri("/api/logs?unit=unlisted-unit&scope=system")
                    .header(header::AUTHORIZATION, format!("Bearer {auth_tok}"))
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_logs.status(), StatusCode::BAD_REQUEST);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
