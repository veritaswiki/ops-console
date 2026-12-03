# Security Policy

## Supported Versions

| Version | Supported |
| --- | --- |
| `1.x` (`v1.1.0+` Rust single-binary) | Yes |
| `<= 0.4.x` (`v0.4.0-legacy` Node.js archive) | No (upgrade to `1.1.0+`) |

---

## Reporting a Vulnerability

**Please do not open public GitHub issues for suspected security vulnerabilities.**

Use **GitHub Private Vulnerability Reporting** (*Security* -> *Advisories* -> *Report a vulnerability*) on this repository and include:

1. Affected binary/crate (`ops-console`, `ops-probe`, `ops-core`, or `web/`) and route or config surface.
2. Minimal reproduction steps or proof-of-concept request.
3. Security impact (authentication bypass, command/SSH option injection, secret leak, or DoS).

We aim to acknowledge reports within **72 hours** and provide an initial triage assessment within **7 days**.

---

## Threat Model

Ops Console is a **read-only-first infrastructure observability control plane** designed for loopback (`127.0.0.1`) or private mesh networks (such as Tailscale Serve on a private tailnet). Do not expose `ops-console` directly to the public internet without upstream authentication and TLS termination.

### Built-In Security Controls (v1.1.x)

- **Zero Shell Execution (Compiler-Enforced)**: Local subprocesses execute exclusively via `ops_core::exec::run_cmd` (`tokio::process::Command` with explicit argument slices, `Stdio::null()`, `kill_on_drop(true)`, and hard wall-clock timeouts). Direct `Command::new` calls outside `ops_core::exec` are denied by workspace Clippy `disallowed-methods`, and `unsafe_code` is forbidden workspace-wide.
- **SSH Option-Injection & Host-Key Defense**: Remote SSH probes (`fleet` and `keepalive`) validate `<user>@<host>` targets via `ops_core::telemetry::validate_ssh_target` (rejecting leading `-` flags and shell metacharacters), enforce `StrictHostKeyChecking` (`"accept-new"` or `"yes"`, rejecting `"no"`), and pass `--` before destination and remote command arguments via `ops_core::exec::run_ssh`.
- **Read-Only First HTTP Surface & CLI-Only Verified Self-Update**: `security.read_only` defaults to `true` and `server.host` defaults to `127.0.0.1`. `ops-console` exposes zero service-mutation, firewall-mutation, file-deletion, or self-update HTTP endpoints. `self-update` runs strictly via local CLI / systemd timers over HTTPS, tracks formal non-draft/non-prerelease GitHub Releases only, verifies SHA-256 digests and sizes before swapping, and automatically rolls back from `.bak` on activation failure.
- **Constant-Time Bearer Authentication & Secret Files**: When `security.api_token` (`OPS_API_TOKEN` or `OPS_API_TOKEN_FILE`) is set, `/api/snapshot`, `/api/timeseries`, `/api/logs`, and `/api/keepalive/spin-probe` require `Authorization: Bearer <token>` verified in constant time. `POST /api/probe/heartbeat` accepts `security.probe_token` (`OPS_PROBE_TOKEN` or `OPS_PROBE_TOKEN_FILE`) with fallback to `api_token`.
- **Allowlisted, Auto-Redacted Journald Logs**: `GET /api/logs` validates unit names (`ops_core::telemetry::is_valid_unit_name`), enforces membership in `logs.allowed_units ∪ local.system_units ∪ local.user_units`, clamps line count (`10..=500`), and scrubs PEM private keys, `Bearer`/`Basic` credentials, URL userinfo secrets, quoted/unquoted key-value secrets, and API/Tailscale tokens via `ops_core::redact::redact_text`.
- **Resource & HTTP Hardening**: API request bodies are capped at `64 KiB`; `POST /api/keepalive/spin-probe` is serialized via an async mutex so concurrent calls cannot induce CPU contention; unmatched `/api/*` routes return `404` JSON; responses set `X-Content-Type-Options: nosniff`, `X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`, and `Cache-Control: no-store` on `/api/*`.
- **Private Data Permissions**: The SQLite directory (`data/`) is initialized `0700` and `ops-console.db` is initialized `0600`; systemd units enforce `NoNewPrivileges=true`, `ProtectSystem=strict`, `PrivateTmp=true`, and `UMask=0077`.

---

## Production Hardening Checklist

1. **Bind Narrowly**: Keep `server.host: "127.0.0.1"` and expose over Tailnet via `tailscale serve` rather than `0.0.0.0`. Avoid Tailscale Funnel unless upstream authentication is enforced (`ops-console` flags `funnel_public` endpoints in Active Signals).
2. **Use Secret Files Over Plaintext Config**: Pass tokens via `OPS_API_TOKEN_FILE` / `OPS_PROBE_TOKEN_FILE` (or `--token-file` on `ops-probe`) pointing to `0600` credential files so secrets do not sit in versioned configs or process argument vectors.
3. **Separate Probe & Console Tokens**: Set a dedicated `OPS_PROBE_TOKEN` for edge `ops-probe` agents so an edge node credential cannot read `GET /api/snapshot` or `GET /api/logs` on the control plane.
4. **Verify SSH Host Keys**: Keep dedicated least-privilege SSH keys for `fleet.ssh_key` and `keepalive.ssh_key` and pre-populate `known_hosts`.
