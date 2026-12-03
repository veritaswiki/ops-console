import { Badge } from "../components/Primitives.tsx";
import { exposurePresentation } from "../format.ts";
import type { NetworkExposureReport, ServicesReport } from "../types.ts";

export function ServicesExposureView({
  services,
  network,
}: {
  services: ServicesReport;
  network: NetworkExposureReport;
}) {
  return (
    <>
      <div className="card">
        <h2>
          <span>Live Exposure Boundaries (Tailscale Serve / Funnel)</span>
          <Badge variant={network.tailscale_online ? "ok" : "critical"}>
            Tailscale{" "}
            {network.tailscale_online
              ? network.tailscale_self_ip || "ONLINE"
              : "DOWN"}
          </Badge>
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
              {network.exposures.map((e) => {
                const badge = exposurePresentation(e.exposure);
                return (
                  <tr key={`${e.port}-${e.target}`}>
                    <td className="mono">:{e.port}</td>
                    <td>
                      <Badge variant={badge.variant}>{badge.label}</Badge>
                    </td>
                    <td className="mono">{e.target}</td>
                    <td className="meta">{e.note}</td>
                  </tr>
                );
              })}
              {network.exposures.length === 0 && (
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
          {network.mihomo_version && (
            <Badge variant={network.mihomo_proxy_ok === false ? "warn" : "info"}>
              mihomo {network.mihomo_version}
            </Badge>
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
              {services.services.map((s) => (
                <tr key={`${s.scope}-${s.name}`}>
                  <td>
                    <strong>{s.name}</strong>
                  </td>
                  <td className="mono">{s.scope}</td>
                  <td>
                    <Badge variant={s.active ? "ok" : "critical"}>
                      {s.state}
                    </Badge>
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
              {services.services.length === 0 && (
                <tr>
                  <td colSpan={5} className="meta">
                    No local services or HTTP probes configured.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>

      {network.peers.length > 0 && (
        <div className="card">
          <h2>Tailscale Mesh Peers ({network.peers.length})</h2>
          <div className="table-wrap">
            <table>
              <thead>
                <tr>
                  <th>Peer</th>
                  <th>Tailscale IP</th>
                  <th>OS</th>
                  <th>Status</th>
                  <th>Path</th>
                </tr>
              </thead>
              <tbody>
                {network.peers.map((p) => (
                  <tr key={`${p.hostname}-${p.tailscale_ip}`}>
                    <td>
                      <strong>{p.hostname}</strong>
                    </td>
                    <td className="mono">{p.tailscale_ip || "—"}</td>
                    <td className="mono">{p.os || "—"}</td>
                    <td>
                      <Badge variant={p.online ? "ok" : "unknown"}>
                        {p.online ? "ONLINE" : "OFFLINE"}
                      </Badge>
                    </td>
                    <td className="mono">
                      {p.active
                        ? p.relay
                          ? `DERP (${p.relay})`
                          : "direct"
                        : "idle"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </>
  );
}
