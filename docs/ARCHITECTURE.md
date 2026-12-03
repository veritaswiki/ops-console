# Ops Console Architecture & Ownership Map

## 1. Crate & Package Dependency Graph

```text
crates/ops-core (SSOT: wire models, config/validation, redact, Linux telemetry, safe argv/SSH exec, formal delta update)
  ├── crates/ops-probe (default-features = false, features = ["update"]; current_thread Tokio runtime)
  └── crates/ops-server (Axum API + rust-embed web/dist + WAL SQLite + SnapshotEngine + collectors + pack-release)
web/ (React 19 + TypeScript + Vite SPA -> web/dist embedded into ops-server)
```

 Dependency direction is strictly acyclic (`ops-core` knows nothing of HTTP, SQLite, or UI; `web/src/views/*` never import each other).

## 2. Module Ownership & Locality Guide (Parallel Agent Development)

| Domain / Concern | Rust Authority | Frontend Authority | Contract / Test Guardrail |
| --- | --- | --- | --- |
| Wire Schemas & Enums | `crates/ops-core/src/model.rs` | `web/src/types.ts` | `crates/ops-core/tests/architecture_contracts.rs` |
| Config & SSOT `inventory.yaml` | `crates/ops-core/src/config.rs` | — | `config::tests::example_yaml_parses_and_validates_cleanly` |
| Linux `/proc`, `df`, `systemctl` | `crates/ops-core/src/telemetry.rs` | `web/src/format.ts` | `telemetry::tests`, `web/test/format.test.ts` |
| Subprocess & SSH Execution | `crates/ops-core/src/exec.rs` | — | `clippy.toml` `disallowed-methods` + `exec::tests` |
| Secret Redaction | `crates/ops-core/src/redact.rs` | — | `redact::tests` |
| Formal Release & Delta Self-Update | `crates/ops-core/src/update.rs` | — (strictly CLI-only, zero HTTP routes) | `update::tests`, `architecture_contracts` API guard |
| 1. Fleet & Host | `collectors/{host,fleet}.rs`, `ops-probe` | `web/src/views/FleetView.tsx` | `fleet::tests`, `ops-probe` backoff tests |
| 2. Services & Exposure | `collectors/{services,network}.rs` | `web/src/views/ServicesExposureView.tsx` | `services::tests`, `network::tests` |
| 3. Keepalive & Steal | `collectors/{keepalive,host}.rs` | `web/src/views/KeepaliveView.tsx` | `keepalive::tests`, `api::trigger_spin_probe` |
| 4. Storage Governance | `collectors/storage.rs` | `web/src/views/StorageView.tsx` | `storage::tests` |
| 5. Logs & Agent Snapshot | `collectors/logs.rs`, `runtime.rs` | `web/src/views/LogsSnapshotView.tsx` | `api::tests`, `config::is_unit_allowed` |
| Alerts & Overall Rollup | `crates/ops-server/src/alerts.rs` | `web/src/components/Primitives.tsx` | `alerts::tests` |
| Persistence (7d Timeseries & Heartbeats) | `crates/ops-server/src/store.rs` | `web/src/api.ts` | `store::tests` |

## 3. Runtime State Ownership

| State | Owner | Persistence | Mutation & Concurrency Rule |
| --- | --- | --- | --- |
| `OpsConfig` | `AppState.config` | Read-only after startup | Validated once via `OpsConfig::load` + `normalize_and_validate` |
| `OpsSnapshot` | `AppState.snapshot` | In-memory `RwLock<Option<OpsSnapshot>>` | Replaced atomically by `SnapshotEngine`; patched in-place on `POST /api/keepalive/spin-probe` |
| `ProbeHeartbeat` map | `AppState.heartbeats` + `Store` | SQLite `probe_heartbeats` + `RwLock` | Updated by `POST /api/probe/heartbeat`; read on every `SnapshotEngine` tick |
| `TimeseriesPoint` log | `Store` (`ops-console.db`) | SQLite `timeseries` (UTC RFC3339, 7d rolling prune) | Appended by `SnapshotEngine`; queried by `GET /api/timeseries` |
| `SpinProbeResult` | `AppState.last_spin` + `spin_lock` | In-memory `RwLock` + `tokio::sync::Mutex<()>` | `spin_lock` guarantees at most one 1s CPU spin probe runs at a time |
| Browser Bearer Token | `web/src/api.ts` | `sessionStorage["ops_console_api_token"]` | Set/cleared by `AuthGateCard` / topbar; injected as `Authorization: Bearer` |
