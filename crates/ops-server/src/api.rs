use crate::collectors::host::run_spin_probe;
use crate::collectors::logs::fetch_unit_logs;
use crate::store::Store;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use ops_core::config::OpsConfig;
use ops_core::model::{OpsSnapshot, ProbeHeartbeat, SpinProbeResult};
use rust_embed::Embed;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Embed)]
#[folder = "../../web/dist"]
struct WebAssets;

pub struct AppState {
    pub config: OpsConfig,
    pub store: Store,
    pub snapshot: RwLock<Option<OpsSnapshot>>,
    pub heartbeats: RwLock<HashMap<String, ProbeHeartbeat>>,
    pub last_spin: RwLock<Option<SpinProbeResult>>,
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/snapshot", get(get_snapshot))
        .route("/api/timeseries", get(get_timeseries))
        .route("/api/logs", get(get_logs))
        .route("/api/probe/heartbeat", post(ingest_heartbeat))
        .route("/api/keepalive/spin-probe", post(trigger_spin_probe))
        .fallback(serve_static)
        .with_state(state)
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
    auth.strip_prefix("Bearer ") == Some(secret)
}

#[derive(Serialize)]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    read_only: bool,
}

async fn health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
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
    #[serde(default = "default_scope")]
    scope: String,
    #[serde(default = "default_lines")]
    lines: usize,
}
fn default_scope() -> String {
    "system".to_string()
}
fn default_lines() -> usize {
    100
}

#[derive(Serialize)]
struct LogsResponse {
    unit: String,
    scope: String,
    lines: Vec<String>,
}

async fn get_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<LogsQuery>,
) -> Result<Json<LogsResponse>, (StatusCode, String)> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err((StatusCode::UNAUTHORIZED, "unauthorized".into()));
    }
    let lines = fetch_unit_logs(&state.config, &q.unit, &q.scope, q.lines)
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
    Json(hb): Json<ProbeHeartbeat>,
) -> Result<StatusCode, StatusCode> {
    let expected = state
        .config
        .security
        .probe_token
        .as_deref()
        .or(state.config.security.api_token.as_deref());
    if !check_bearer(expected, &headers) {
        return Err(StatusCode::UNAUTHORIZED);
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

/// Runs a read-only 1-second CPU spin probe to check whether the host is
/// currently CFS-throttled (safe even in read_only mode).
async fn trigger_spin_probe(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<SpinProbeResult>, StatusCode> {
    if !check_bearer(state.config.security.api_token.as_deref(), &headers) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let result = run_spin_probe(0).await;
    *state.last_spin.write().await = Some(result.clone());
    Ok(Json(result))
}

async fn serve_static(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let candidate = if path.is_empty() { "index.html" } else { path };

    let asset = WebAssets::get(candidate).or_else(|| WebAssets::get("index.html"));
    match asset {
        Some(file) => {
            let mime = mime_guess::from_path(candidate).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref())], file.data).into_response()
        }
        None => (StatusCode::NOT_FOUND, "UI assets not embedded").into_response(),
    }
}
