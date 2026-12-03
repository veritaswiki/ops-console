# Ops Console v1.1.0 (Rust)

[中文文档](README.zh-CN.md)

A **single-binary, SSOT-driven, read-only-first** personal infrastructure control plane rewritten from first principles in Rust (`axum` + `rusqlite` + `rust-embed`).

> The legacy v0.4.0 Node.js codebase is preserved at git tag `v0.4.0-legacy`.

## Why Ops Console Was Rewritten from First Principles

- **Cut ~90% of non-ops bloat**: Removed AI agent orchestration, Linear boards, self-evolution PR engines, plugin SDKs, and heavy chart/motion frameworks that overlapped with dedicated AI coding tools.
- **Single binary, micro-RAM friendly**: `ops-console` embeds the 5-view UI directly in one Rust binary (< 30 MiB RSS). `ops-probe` runs on 512 MiB RAM edge VPS nodes with < 8 MiB RSS and **exponential backoff** so stopping the control plane never triggers SSH/HTTP reconnect storms.
- **Live exposure truth**: Parses `tailscale serve status --json` directly and highlights **Public Funnel** endpoints vs **Tailnet Only** endpoints so docs and reality never drift.
- **Built for real cloud-host ops**: Native `/proc/stat` steal% tracking, 1-second read-only CPU spin throttle probe, remote keepalive monitoring, A/B/C tiered storage governance, and one-shot `GET /api/snapshot` (or `ops-console --snapshot-once`) for AI agents.
- **Formal-release incremental self-update**: Both `ops-console` and `ops-probe` support CLI-only formal GitHub Release updates (`self-update`) using pure-Rust `bsdiff40` binary deltas (`qbsdiff`) with SHA-256 verification, automatic full-binary fallback, atomic swap, `.bak` backup, and automatic rollback if service restart fails.

## Architecture

- `crates/ops-core`: Canonical SSOT — wire models & enums (`model`), YAML config + `inventory.yaml` validator (`config`), secret redaction (`redact`), Linux `/proc`/`df`/`systemctl` parsers (`telemetry`), argv/SSH execution (`exec`), and formal-release delta self-updater (`update`).
- `crates/ops-server` (`ops-console` binary): Axum HTTP API (`api`), embedded web UI (`rust-embed`), bundled WAL SQLite store (`store`), dual-cadence `SnapshotEngine` (`runtime`), pure alert evaluator (`alerts`), concurrent read-only collectors, plus `self-update` and `pack-release` CLI subcommands.
- `crates/ops-probe` (`ops-probe` binary): Single-threaded edge heartbeat agent with capped exponential backoff (`--interval-secs 30 --max-backoff-secs 600`, optional `--token-file`) and `self-update` CLI subcommand.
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

## Formal-Release Self-Update & Systemd Timers

`self-update` tracks **formal stable GitHub Releases only** (`draft: false`, `prerelease: false`, clean `MAJOR.MINOR.PATCH` semver — drafts and pre-releases are never installed). When a matching `.delta` patch exists for the current binary's SHA-256, only the incremental patch is downloaded; otherwise (or on any delta mismatch), it falls back to the full verified formal release binary automatically.

```bash
# Dry-run check (prints transfer mode: delta vs full)
ops-console self-update --check
ops-probe self-update --check

# Apply formal update and restart systemd unit (auto-rolls back from .bak on failure)
sudo /usr/local/bin/ops-console self-update --restart-service ops-console.service
sudo /usr/local/bin/ops-probe self-update --restart-service ops-probe.service

# Manual rollback to previous .bak binary
sudo /usr/local/bin/ops-probe self-update --rollback --restart-service ops-probe.service
```

Optional daily systemd timers with randomized jitter are provided in [`deploy/ops-console-update.timer`](deploy/ops-console-update.timer) and [`deploy/ops-probe-update.timer`](deploy/ops-probe-update.timer).

## Security Invariants

1. **Zero shell injection**: All local commands use direct `Command::new(program).args([...])` with hard timeouts — never `sh -c`.
2. **Read-only HTTP boundary**: Loopback binding (`127.0.0.1:4320`), `security.read_only: true`, optional `OPS_API_TOKEN` / `OPS_PROBE_TOKEN` Bearer auth, and zero HTTP self-update endpoints (`self-update` is strictly CLI/systemd-timer only).
3. **Allowlisted, auto-redacted logs**: `GET /api/logs` only reads units listed in config and strips Bearer tokens, API keys, and private keys before returning.
4. **Configurable SSH host-key policy**: `fleet.strict_host_key_checking` accepts `"accept-new"` (default) or `"yes"` and rejects insecure `"no"`.
5. **Private data permissions**: SQLite store and `data/` directory are initialized with `0600` / `0700`.

## License

MIT
