# AGENTS.md — Ops Console v1.0.0

## Workspace Layout & Ownership

- `crates/ops-core/`: Canonical SSOT crate — wire models (`model`), YAML config + `inventory.yaml` loader & validator (`config`), secret redaction (`redact`), Linux `/proc` / `df` / `systemctl` parsers (`telemetry`), and argv-only subprocess/SSH execution (`exec`).
- `crates/ops-server/`: `ops-console` binary — Axum HTTP router (`api`), dual-cadence `SnapshotEngine` (`runtime`), pure alert evaluation (`alerts`), WAL SQLite store (`store`), concurrent read-only collectors (`collectors/*`), and `rust-embed` static UI.
- `crates/ops-probe/`: `ops-probe` binary — edge heartbeat agent (`ops-core` with `default-features = false, features = ["exec"]`, single-threaded Tokio runtime, capped exponential backoff).
- `web/`: Minimal 5-view React 19 + TypeScript + Vite SPA (`src/types.ts`, `src/api.ts`, `src/format.ts`, `src/components/Primitives.tsx`, `src/views/*`, and `test/*.test.ts`).
- `docs/`: Architecture map (`docs/ARCHITECTURE.md`) and Architecture Decision Records (`docs/adr/`).

## Enforceable Invariants

1. **No shell or raw process spawning**: Always invoke local binaries via `ops_core::exec::run_cmd` and SSH via `ops_core::exec::run_ssh` (never `sh -c`). Direct `Command::new` outside `ops_core::exec` is blocked by `clippy.toml` `disallowed-methods`.
2. **No `unsafe` or production `.unwrap()`**: Enforced across all crates via `[workspace.lints]` (`unsafe_code = "forbid"`, `clippy::unwrap_used = "deny"`).
3. **1-to-1 Rust ↔ TypeScript wire parity**: Any change to `crates/ops-core/src/model.rs` must update `web/src/types.ts`; `crates/ops-core/tests/architecture_contracts.rs` fails `cargo test` on any struct/field/enum drift.
4. **Read-only & privacy defaults**: Keep `security.read_only = true` and `server.host = "127.0.0.1"` as defaults. Never commit real IPs, domains, emails, tokens, or personal paths; use `127.0.0.1`, `100.64.x.x`, `198.51.100.x`, `example.com` (verified by contract tests).
5. **Build order**: Build `web/dist` (`npm --prefix web run build`) before `cargo build` / `cargo test` because `rust-embed` compiles `web/dist` into `ops-console`.

## Verification

```bash
npm --prefix web test
npm --prefix web run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
```
