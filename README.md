# Ops Console v1.0.0 (Rust)

[中文文档](README.zh-CN.md)

A **single-binary, SSOT-driven, read-only-first** personal infrastructure control plane rewritten from first principles in Rust (`axum` + `rusqlite` + `rust-embed`).

> The legacy v0.4.0 Node.js codebase is preserved at git tag `v0.4.0-legacy`.

## Why v1.0.0 Was Rewritten from First Principles

- **Cut ~90% of non-ops bloat**: Removed AI agent orchestration, Linear boards, self-evolution PR engines, plugin SDKs, and heavy chart/motion frameworks that overlapped with dedicated AI coding tools.
- **Single binary, micro-RAM friendly**: `ops-console` embeds the 5-view UI directly in one Rust binary (< 30 MiB RSS). `ops-probe` runs on 512 MiB RAM edge VPS nodes with < 8 MiB RSS and **exponential backoff** so stopping the control plane never triggers SSH/HTTP reconnect storms.
- **Live exposure truth**: Parses `tailscale serve status --json` directly and highlights **Public Funnel** endpoints vs **Tailnet Only** endpoints so docs and reality never drift.
- **Built for real cloud-host ops**: Native `/proc/stat` steal% tracking, 1-second read-only CPU spin throttle probe, remote keepalive monitoring, A/B/C tiered storage governance, and one-shot `GET /api/snapshot` (or `ops-console --snapshot-once`) for AI agents.

## Architecture

- `crates/ops-core`: Canonical SSOT — wire models & enums (`model`), YAML config + `inventory.yaml` validator (`config`), secret redaction (`redact`), Linux `/proc`/`df`/`systemctl` parsers (`telemetry`), and argv/SSH execution (`exec`).
- `crates/ops-server` (`ops-console` binary): Axum HTTP API (`api`), embedded web UI (`rust-embed`), bundled WAL SQLite store (`store`), dual-cadence `SnapshotEngine` (`runtime`), pure alert evaluator (`alerts`), and concurrent read-only collectors.
- `crates/ops-probe` (`ops-probe` binary): Single-threaded edge heartbeat agent with capped exponential backoff (`--interval-secs 30 --max-backoff-secs 600`, optional `--token-file`).
- `web/`: Modular 5-view React + TypeScript + Vite UI (`FleetView`, `ServicesExposureView`, `KeepaliveView`, `StorageView`, `LogsSnapshotView`) locked 1-to-1 to `ops-core` wire contracts.
- See [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) and [`docs/adr/0001-canonical-rust-architecture.md`](docs/adr/0001-canonical-rust-architecture.md) for ownership and contract rules.

## Quick Start

```bash
# 1. Build embedded UI
cd web && npm install && npm run build && cd ..

# 2. Build Rust workspace
cargo build --release --workspace

# 3. Copy & edit config
cp ops-console.example.yaml ops-console.yaml

# 4. Run control plane (default: 127.0.0.1:4320, read-only)
./target/release/ops-console --config ops-console.yaml

# Or emit a single JSON snapshot for CLI / AI agent consumption
./target/release/ops-console --config ops-console.yaml --snapshot-once
```

## Security Invariants

1. **Zero shell injection**: All local commands use direct `Command::new(program).args([...])` with hard timeouts — never `sh -c`.
2. **Read-only by default**: Loopback binding (`127.0.0.1:4320`), `security.read_only: true`, optional `OPS_API_TOKEN` / `OPS_PROBE_TOKEN` Bearer auth.
3. **Allowlisted, auto-redacted logs**: `GET /api/logs` only reads units listed in config and strips Bearer tokens, API keys, and private keys before returning.
4. **Private data permissions**: SQLite store and `data/` directory are initialized with `0600` / `0700`.

## License

MIT
