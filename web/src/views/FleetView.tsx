import { Badge, KpiCard } from "../components/Primitives.tsx";
import { computeMemPct, fmtGiB } from "../format.ts";
import type {
  FleetNodeSnapshot,
  HostMetrics,
  ServicesReport,
} from "../types.ts";

export function FleetView({
  host,
  fleet,
  services,
}: {
  host: HostMetrics;
  fleet: FleetNodeSnapshot[];
  services: ServicesReport;
}) {
  const memPct = computeMemPct(host.mem_used_mib, host.mem_total_mib);
  const reachableCount = fleet.filter((n) => n.reachable).length;
  const failedUnitsCount =
    services.failed_system_units.length + services.failed_user_units.length;

  return (
    <>
      <div className="kpi-grid">
        <KpiCard
          label={`CPU (${host.cpu_cores} vCPU)`}
          value={`${host.cpu_user_pct.toFixed(1)}%`}
          sub={`steal ${host.cpu_steal_pct.toFixed(1)}% · load ${host.load_1m.toFixed(2)}`}
        />
        <KpiCard
          label="Memory"
          value={`${fmtGiB(host.mem_used_mib)} / ${fmtGiB(host.mem_total_mib)}`}
          sub={`avail ${fmtGiB(host.mem_available_mib)} (${memPct}% used)`}
        />
        <KpiCard
          label="Fleet Reachable"
          value={`${reachableCount} / ${fleet.length}`}
          sub="SSOT inventory + probe heartbeats"
        />
        <KpiCard
          label="Failed Systemd Units"
          value={failedUnitsCount}
          sub="system + user scopes"
        />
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
              {fleet.map((n) => (
                <tr key={n.id}>
                  <td>
                    <strong>{n.id}</strong>
                    <div className="meta">{n.display_name}</div>
                  </td>
                  <td className="mono">{n.role}</td>
                  <td>
                    <Badge variant={n.reachable ? "ok" : "warn"}>
                      {n.reachable ? n.source.toUpperCase() : "OFFLINE"}
                    </Badge>
                  </td>
                  <td className="mono">{n.cpu_cores ? `${n.cpu_cores}C` : "—"}</td>
                  <td className="mono">
                    {n.mem_avail_mib != null && n.mem_total_mib != null
                      ? `${fmtGiB(n.mem_avail_mib)} / ${fmtGiB(n.mem_total_mib)}`
                      : "—"}
                  </td>
                  <td className="mono">
                    {n.disk_used_pct != null
                      ? `${n.disk_used_pct}% (${n.disk_avail_gib ?? 0}G free)`
                      : "—"}
                  </td>
                  <td className="mono">
                    {n.load_1m != null ? n.load_1m.toFixed(2) : "—"}
                  </td>
                  <td className="mono">
                    {n.services.join(", ") || n.error || "—"}
                  </td>
                </tr>
              ))}
              {fleet.length === 0 && (
                <tr>
                  <td colSpan={8} className="meta">
                    No fleet nodes configured. Point fleet.inventory_path to
                    inventory.yaml.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </div>
    </>
  );
}
