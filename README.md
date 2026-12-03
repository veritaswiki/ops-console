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

- `crates/ops-core`: Shared data models, YAML config & SSOT `inventory.yaml` loader, secret redaction.
- `crates/ops-server` (`ops-console` binary): Axum HTTP API, embedded web UI (`rust-embed`), bundled SQLite timeseries store, concurrent read-only collectors (`host`, `services`, `network`, `keepalive`, `storage`, `fleet`, `logs`).
- `crates/ops-probe` (`ops-probe` binary): Lightweight edge heartbeat agent with capped exponential backoff (`--interval-secs 30 --max-backoff-secs 600`).
- `web/`: Minimal 5-view React + TypeScript + Vite UI (Fleet, Services & Exposure, Keepalive & Steal, Storage Governance, Logs & Snapshot).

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
