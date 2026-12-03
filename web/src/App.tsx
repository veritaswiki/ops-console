import { useEffect, useState } from "react";
import type { OpsSnapshot, SpinProbeResult } from "./types";

type TabId = "fleet" | "services" | "keepalive" | "storage" | "logs";

function fmtUptime(secs: number): string {
  const d = Math.floor(secs / 86400);
  const h = Math.floor((secs % 86400) / 3600);
  return d > 0 ? `${d}d ${h}h` : `${h}h ${Math.floor((secs % 3600) / 60)}m`;
}

function fmtGiB(mib: number): string {
  return mib >= 1024 ? `${(mib / 1024).toFixed(1)} GiB` : `${mib} MiB`;
}

export function App() {
  const [tab, setTab] = useState<TabId>("fleet");
  const [snap, setSnap] = useState<OpsSnapshot | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [spinning, setSpinning] = useState(false);
  const [spinResult, setSpinResult] = useState<SpinProbeResult | null>(null);

  const [logUnit, setLogUnit] = useState("tailscaled");
  const [logScope, setLogScope] = useState<"system" | "user">("system");
  const [logLines, setLogLines] = useState<string[]>([]);
  const [logErr, setLogErr] = useState<string | null>(null);

  const fetchSnapshot = async () => {
    try {
      const r = await fetch("/api/snapshot");
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const data: OpsSnapshot = await r.json();
      setSnap(data);
      if (data.keepalive.last_spin_probe) {
        setSpinResult(data.keepalive.last_spin_probe);
      }
      setErr(null);
    } catch (e) {
      setErr(String(e));
    }
  };

  useEffect(() => {
    fetchSnapshot();
    const t = setInterval(fetchSnapshot, 15000);
    return () => clearInterval(t);
  }, []);

  const runSpinProbe = async () => {
    setSpinning(true);
    try {
      const r = await fetch("/api/keepalive/spin-probe", { method: "POST" });
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const res: SpinProbeResult = await r.json();
      setSpinResult(res);
    } catch (e) {
      setErr(String(e));
    } finally {
      setSpinning(false);
    }
  };

  const fetchLogs = async () => {
    setLogErr(null);
    try {
      const r = await fetch(
        `/api/logs?unit=${encodeURIComponent(logUnit)}&scope=${logScope}&lines=120`
      );
      if (!r.ok) {
        const msg = await r.text();
        throw new Error(msg || `HTTP ${r.status}`);
      }
      const data = await r.json();
      setLogLines(data.lines || []);
    } catch (e) {
      setLogErr(String(e));
      setLogLines([]);
    }
  };

  if (err && !snap) {
    return (
      <div className="shell">
        <div className="card">
          <h2>Ops Console — Connection Error</h2>
          <p className="meta">{err}</p>
        </div>
      </div>
    );
  }

  if (!snap) {
    return (
      <div className="shell">
        <div className="meta">Loading live snapshot…</div>
      </div>
    );
  }

  const memPct =
    snap.host.mem_total_mib > 0
      ? Math.round((snap.host.mem_used_mib / snap.host.mem_total_mib) * 100)
      : 0;

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand">
          <h1>Ops Console</h1>
          <span className={`badge ${snap.overall}`}>{snap.overall.toUpperCase()}</span>
          <span className="badge info">v{snap.version}</span>
          {snap.read_only && <span className="badge ok">READ-ONLY</span>}
        </div>
        <div className="meta">
          {snap.host.hostname} · up {fmtUptime(snap.host.uptime_secs)} ·{" "}
          {new Date(snap.generated_at).toLocaleTimeString()}
        </div>
      </header>

      <nav className="tabs">
        {(
          [
            ["fleet", "1. Fleet & Host"],
            ["services", "2. Services & Exposure"],
            ["keepalive", "3. Keepalive & Steal"],
            ["storage", "4. Storage Governance"],
            ["logs", "5. Logs & Snapshot"],
          ] as [TabId, string][]
        ).map(([id, label]) => (
          <button
            key={id}
            className={`tab ${tab === id ? "active" : ""}`}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </nav>

      {snap.alerts.length > 0 && (
        <div className="card">
          <h2>Active Signals ({snap.alerts.length})</h2>
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            {snap.alerts.map((a) => (
              <div key={a.id} style={{ display: "flex", gap: 10, alignItems: "center" }}>
                <span className={`badge ${a.severity}`}>{a.severity.toUpperCase()}</span>
                <strong>{a.title}</strong>
                <span className="meta">{a.detail}</span>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "fleet" && (
        <>
          <div className="kpi-grid">
            <div className="card">
              <div className="kpi-label">CPU ({snap.host.cpu_cores} vCPU)</div>
              <div className="kpi-value">{snap.host.cpu_user_pct.toFixed(1)}%</div>
              <div className="kpi-sub">
                steal {snap.host.cpu_steal_pct.toFixed(1)}% · load {snap.host.load_1m.toFixed(2)}
              </div>
            </div>
            <div className="card">
              <div className="kpi-label">Memory</div>
              <div className="kpi-value">
                {fmtGiB(snap.host.mem_used_mib)} / {fmtGiB(snap.host.mem_total_mib)}
              </div>
              <div className="kpi-sub">
                avail {fmtGiB(snap.host.mem_available_mib)} ({memPct}% used)
              </div>
            </div>
            <div className="card">
              <div className="kpi-label">Fleet Reachable</div>
              <div className="kpi-value">
                {snap.fleet.filter((n) => n.reachable).length} / {snap.fleet.length}
              </div>
              <div className="kpi-sub">SSOT inventory + probe heartbeats</div>
            </div>
            <div className="card">
              <div className="kpi-label">Failed Systemd Units</div>
              <div className="kpi-value">
                {snap.services.failed_system_units.length + snap.services.failed_user_units.length}
              </div>
              <div className="kpi-sub">system + user scopes</div>
            </div>
          </div>

          <div className="card">
            <h2>VPS Fleet Inventory & Headroom</h2>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Node</th>
                    <th>Role</th>
                    <th>Status</th>
                    <th>CPU</th>
                    <th>RAM Avail / Total</th>
                    <th>Disk /</th>
                    <th>Load</th>
                    <th>Services</th>
                  </tr>
                </thead>
                <tbody>
                  {snap.fleet.map((n) => (
                    <tr key={n.id}>
                      <td>
                        <strong>{n.id}</strong>
                        <div className="meta">{n.display_name}</div>
                      </td>
                      <td className="mono">{n.role}</td>
                      <td>
                        <span className={`badge ${n.reachable ? "ok" : "warn"}`}>
                          {n.reachable ? n.source.toUpperCase() : "OFFLINE"}
                        </span>
                      </td>
                      <td className="mono">{n.cpu_cores ? `${n.cpu_cores}C` : "—"}</td>
                      <td className="mono">
                        {n.mem_avail_mib != null && n.mem_total_mib != null
                          ? `${fmtGiB(n.mem_avail_mib)} / ${fmtGiB(n.mem_total_mib)}`
                          : "—"}
                      </td>
                      <td className="mono">
                        {n.disk_used_pct != null
                          ? `${n.disk_used_pct}% (${n.disk_avail_gib}G free)`
                          : "—"}
                      </td>
                      <td className="mono">{n.load_1m != null ? n.load_1m.toFixed(2) : "—"}</td>
                      <td className="mono">{n.services.join(", ") || n.error || "—"}</td>
                    </tr>
                  ))}
                  {snap.fleet.length === 0 && (
                    <tr>
                      <td colSpan={8} className="meta">
                        No fleet nodes configured. Point fleet.inventory_path to inventory.yaml.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}

      {tab === "services" && (
        <>
          <div className="card">
            <h2>
              <span>Live Exposure Boundaries (Tailscale Serve / Funnel)</span>
              <span className={`badge ${snap.network.tailscale_online ? "ok" : "critical"}`}>
                Tailscale {snap.network.tailscale_online ? snap.network.tailscale_self_ip : "DOWN"}
              </span>
            </h2>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Port</th>
                    <th>Boundary</th>
                    <th>Upstream Target</th>
                    <th>Note</th>
                  </tr>
                </thead>
                <tbody>
                  {snap.network.exposures.map((e) => (
                    <tr key={`${e.port}-${e.target}`}>
                      <td className="mono">:{e.port}</td>
                      <td>
                        <span
                          className={`badge ${
                            e.exposure === "funnel_public" ? "warn" : "ok"
                          }`}
                        >
                          {e.exposure === "funnel_public" ? "PUBLIC FUNNEL" : "TAILNET ONLY"}
                        </span>
                      </td>
                      <td className="mono">{e.target}</td>
                      <td className="meta">{e.note}</td>
                    </tr>
                  ))}
                  {snap.network.exposures.length === 0 && (
                    <tr>
                      <td colSpan={4} className="meta">
                        No Tailscale Serve/Funnel entries detected.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>

          <div className="card">
            <h2>
              <span>Core Services & HTTP Probes</span>
              {snap.network.mihomo_version && (
                <span className="badge info">mihomo {snap.network.mihomo_version}</span>
              )}
            </h2>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Name</th>
                    <th>Scope</th>
                    <th>Status</th>
                    <th>Memory / Latency</th>
                    <th>Detail</th>
                  </tr>
                </thead>
                <tbody>
                  {snap.services.services.map((s) => (
                    <tr key={`${s.scope}-${s.name}`}>
                      <td><strong>{s.name}</strong></td>
                      <td className="mono">{s.scope}</td>
                      <td>
                        <span className={`badge ${s.active ? "ok" : "critical"}`}>
                          {s.state}
                        </span>
                      </td>
                      <td className="mono">
                        {s.memory_mib != null
                          ? `${s.memory_mib.toFixed(0)} MiB`
                          : s.latency_ms != null
                          ? `${s.latency_ms} ms`
                          : "—"}
                      </td>
                      <td className="mono">{s.http_url || "systemd"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}

      {tab === "keepalive" && (
        <div className="card">
          <h2>
            <span>Cloud Host Keepalive & CPU Throttle Guard</span>
            <button className="btn" onClick={runSpinProbe} disabled={spinning}>
              {spinning ? "Probing (1s)…" : "Run 1s Read-Only Spin Probe"}
            </button>
          </h2>
          <div className="kpi-grid">
            <div className="card">
              <div className="kpi-label">Remote Keepalive</div>
              <div className="kpi-value">
                <span className={`badge ${snap.keepalive.remote_active ? "ok" : "warn"}`}>
                  {snap.keepalive.enabled ? snap.keepalive.status_text : "DISABLED"}
                </span>
              </div>
              <div className="kpi-sub">
                {snap.keepalive.remote_host || "—"} ({snap.keepalive.remote_service || "—"})
              </div>
            </div>
            <div className="card">
              <div className="kpi-label">7d Unthrottle Triggers</div>
              <div className="kpi-value">{snap.keepalive.recent_triggers}</div>
              <div className="kpi-sub">Level-2 unthrottle events</div>
            </div>
            <div className="card">
              <div className="kpi-label">Live CPU Steal</div>
              <div className="kpi-value">{snap.keepalive.local_steal_pct.toFixed(1)}%</div>
              <div className="kpi-sub">
                {snap.keepalive.throttled_suspected ? "THROTTLED SUSPECTED" : "Normal"}
              </div>
            </div>
          </div>

          {spinResult && (
            <div className="card">
              <h2>Last 1s Spin Probe Result</h2>
              <div className="meta">
                wall={spinResult.wall_ms}ms · cpu={spinResult.cpu_ms}ms · ratio=
                <strong>{spinResult.ratio_pct.toFixed(1)}%</strong> · steal=
                {spinResult.steal_pct.toFixed(1)}% · verdict={" "}
                <span className={`badge ${spinResult.throttled ? "critical" : "ok"}`}>
                  {spinResult.throttled ? "THROTTLED" : "FULL SPEED"}
                </span>
              </div>
            </div>
          )}
        </div>
      )}

      {tab === "storage" && (
        <>
          <div className="kpi-grid">
            {snap.storage.mounts.map((m) => (
              <div className="card" key={m.mount}>
                <div className="kpi-label">
                  {m.mount} ({m.filesystem})
                </div>
                <div className="kpi-value">{m.used_pct}%</div>
                <div className="kpi-sub">
                  {m.used_gib}G / {m.total_gib}G ({m.avail_gib}G free)
                </div>
                <div className="bar">
                  <div
                    className={`bar-fill ${m.severity}`}
                    style={{ width: `${Math.min(100, m.used_pct)}%` }}
                  />
                </div>
              </div>
            ))}
            {snap.storage.docker && (
              <div className="card">
                <div className="kpi-label">Docker</div>
                <div className="kpi-value">
                  {snap.storage.docker.running_containers} / {snap.storage.docker.total_containers}
                </div>
                <div className="kpi-sub">
                  images {snap.storage.docker.images_size} · reclaim{" "}
                  {snap.storage.docker.reclaimable_hint}
                </div>
              </div>
            )}
            {snap.storage.backup_freshness_hours != null && (
              <div className="card">
                <div className="kpi-label">Backup Freshness</div>
                <div className="kpi-value">{snap.storage.backup_freshness_hours}h</div>
                <div className="kpi-sub">age since latest SUCCESS snapshot</div>
              </div>
            )}
          </div>

          <div className="card">
            <h2>Tiered Storage Audit (A: Cache/Retired · B: Build/Old · C: Protected)</h2>
            <div className="table-wrap">
              <table>
                <thead>
                  <tr>
                    <th>Tier</th>
                    <th>Path</th>
                    <th>Size</th>
                    <th>Policy / Reason</th>
                  </tr>
                </thead>
                <tbody>
                  {snap.storage.candidates.map((c) => (
                    <tr key={c.path}>
                      <td>
                        <span
                          className={`badge ${
                            c.protected ? "info" : c.tier === "A" ? "ok" : "warn"
                          }`}
                        >
                          TIER {c.tier}
                          {c.protected ? " · PROTECTED" : ""}
                        </span>
                      </td>
                      <td className="mono">{c.path}</td>
                      <td className="mono">{fmtGiB(c.size_mib)}</td>
                      <td className="meta">{c.reason}</td>
                    </tr>
                  ))}
                  {snap.storage.candidates.length === 0 && (
                    <tr>
                      <td colSpan={4} className="meta">
                        No audit_paths configured in storage settings.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>
          </div>
        </>
      )}

      {tab === "logs" && (
        <>
          <div className="card">
            <h2>Allowlisted Journald Logs (Auto-Redacted)</h2>
            <div className="controls">
              <input
                value={logUnit}
                onChange={(e) => setLogUnit(e.target.value)}
                placeholder="unit name (e.g. tailscaled)"
              />
              <select
                value={logScope}
                onChange={(e) => setLogScope(e.target.value as "system" | "user")}
              >
                <option value="system">system</option>
                <option value="user">user</option>
              </select>
              <button className="btn" onClick={fetchLogs}>
                Fetch Logs
              </button>
            </div>
            {logErr && <div className="meta" style={{ color: "var(--crit)" }}>{logErr}</div>}
            <div className="log-box">
              {logLines.length > 0 ? logLines.join("\n") : "Click Fetch Logs to inspect an allowlisted unit."}
            </div>
          </div>

          <div className="card">
            <h2>AI Agent Snapshot (`GET /api/snapshot`)</h2>
            <div className="log-box">{JSON.stringify(snap, null, 2)}</div>
          </div>
        </>
      )}
    </div>
  );
}
