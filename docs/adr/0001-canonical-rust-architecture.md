# ADR 0001: Canonical SSOT Boundaries and Machine-Enforced Architecture for v1.0.x

- **Status**: Accepted
- **Date**: 2026-12-03

## Context

Following the `v1.0.0` Rust rewrite from legacy Node.js (`v0.4.0-legacy`), several structural duplications and boundary gaps remained across `ops-core`, `ops-server`, `ops-probe`, and `web/`:

1. `/proc/*` parsers, `df -PB1` parsing, systemd noise unit prefixes, and uptime/rounding helpers were duplicated across `ops-probe` and `ops-server`.
2. `ops-probe` spawned subprocesses directly without timeouts and pulled unused `regex`/`serde_yaml` dependencies plus a multi-threaded Tokio runtime onto ~450 MiB edge VPS nodes.
3. SSH argument construction was duplicated between `fleet` and `keepalive` without `--` option-injection termination.
4. `ServerConfig.fleet_poll_interval_secs` and `LogsConfig.default_lines` were dead config fields, and SQLite 7-day pruning compared RFC3339 `T` timestamps against space-separated `datetime('now', '-7 days')`.
5. Stringly-typed wire fields in `ops-core::model` could silently drift from `web/src/types.ts`, and `web/src/App.tsx` was a single 511-line monolith lacking `OPS_API_TOKEN` Bearer unlock support.

## Decisions

1. **`ops-core` as Canonical SSOT with Cargo Feature Gates**:
   - `ops-core::model` owns all HTTP/CLI wire structs and serde-compatible domain enums (`Severity`, `ServiceScope`, `LogScope`, `ExposureKind`, `StorageTier`, `NodeSource`, `AlertCategory`).
   - `ops-core::telemetry` owns all pure Linux `/proc`, `df`, `systemctl` business-service filtering, and unit/SSH target validation.
   - `ops-core::exec` owns `run_cmd`, `run_ssh` (enforcing `--` before destination + command), and `shutdown_signal` (`SIGINT` + `SIGTERM`).
   - `ops-probe` depends on `ops-core` with `default-features = false, features = ["exec"]` and uses `#[tokio::main(flavor = "current_thread")]` to minimize RSS and binary size on edge nodes.
2. **Dual-Cadence `SnapshotEngine` & UTC SQLite Store**:
   - `ops-server::runtime::SnapshotEngine` samples local host/service metrics every `sample_interval_secs` while gating remote SSH fallback probes by `fleet_poll_interval_secs` and merging live `ops-probe` heartbeats on every tick.
   - `ops-server::store::Store` normalizes timestamps to fixed-width UTC RFC3339 (`YYYY-MM-DDTHH:MM:SS.sssZ`) so indexed `ts < ?1` pruning is exact and deterministic.
3. **5-View Frontend Isolation & Bearer Session Gate**:
   - `web/src/views/` isolates each operational pillar (`Fleet`, `ServicesExposure`, `Keepalive`, `Storage`, `LogsSnapshot`) behind `web/src/api.ts` and `web/src/format.ts`, tested via Node's native TypeScript test runner with zero extra npm dependencies.
4. **Machine-Enforced Guardrails**:
   - `[workspace.lints]` forbids `unsafe_code` and denies `clippy::unwrap_used` and `clippy::disallowed_methods`.
   - `clippy.toml` bans `std::process::Command::new` and `tokio::process::Command::new` outside `ops_core::exec::run_cmd`.
   - `crates/ops-core/tests/architecture_contracts.rs` asserts 1-to-1 field and enum parity between `ops_core::model` JSON serialization and `web/src/types.ts`, plus `ops-console.example.yaml` validity and IP sanitization.

## Consequences

- Adding or renaming any wire field or enum variant fails `cargo test` immediately until both Rust and TypeScript contracts match.
- Parallel agents can modify any of the 5 ops pillars (`collectors/<pillar>.rs` + `web/src/views/<Pillar>View.tsx`) without touching shared orchestration code.
- All existing CLI flags, environment variables, YAML configuration files, and HTTP JSON contracts remain 100% backward-compatible.
