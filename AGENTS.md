# AGENTS.md — Ops Console v1.0.0

## Workspace Layout

- `crates/ops-core/`: Shared models, YAML config & SSOT `inventory.yaml` parser, secret redaction.
- `crates/ops-server/`: `ops-console` binary — Axum HTTP API, embedded web UI (`web/dist`), SQLite timeseries/heartbeat store, read-only collectors.
- `crates/ops-probe/`: `ops-probe` binary — lightweight node heartbeat agent with capped exponential backoff.
- `web/`: Minimal 5-view React + TypeScript + Vite UI embedded via `rust-embed`.

## Invariants

1. **No shell injection**: Always invoke local binaries via `crate::exec::run_cmd` (`Command::new` + argv), never `sh -c`.
2. **Read-only first**: Keep `security.read_only = true` and `server.host = "127.0.0.1"` as defaults.
3. **No secrets in repo**: Never commit real IPs, domains, emails, tokens, or personal home paths; use `100.64.x.x`, `198.51.100.x`, `example.com`.
4. **Build order**: `web/dist` must be built (`cd web && npm run build`) before `cargo build` because `rust-embed` compiles it into `ops-console`.

## Verification

```bash
cd web && npm run build && cd ..
cargo test --workspace
cargo build --release --workspace
```
