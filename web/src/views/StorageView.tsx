import { Badge, KpiCard } from "../components/Primitives.tsx";
import { fmtGiB, storageCandidateBadge } from "../format.ts";
import type { StorageReport } from "../types.ts";

export function StorageView({ storage }: { storage: StorageReport }) {
  return (
    <>
      <div className="kpi-grid">
        {storage.mounts.map((m) => (
          <KpiCard
            key={m.mount}
            label={`${m.mount} (${m.filesystem})`}
            value={`${m.used_pct}%`}
            sub={`${m.used_gib}G / ${m.total_gib}G (${m.avail_gib}G free)`}
          >
            <div className="bar">
              <div
                className={`bar-fill ${m.severity}`}
                style={{ width: `${Math.min(100, m.used_pct)}%` }}
              />
            </div>
          </KpiCard>
        ))}

        {storage.docker && (
          <KpiCard
            label="Docker"
            value={`${storage.docker.running_containers} / ${storage.docker.total_containers}`}
            sub={`images ${storage.docker.images_size} · reclaim ${storage.docker.reclaimable_hint}`}
          />
        )}

        {storage.backup_freshness_hours != null && (
          <KpiCard
            label="Backup Freshness"
            value={`${storage.backup_freshness_hours}h`}
            sub="age since latest SUCCESS snapshot"
          />
        )}
      </div>

      <div className="card">
        <h2>
          Tiered Storage Audit (A: Cache/Retired · B: Build/Old · C: Protected)
        </h2>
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
              {storage.candidates.map((c) => {
                const badge = storageCandidateBadge(c);
                return (
                  <tr key={c.path}>
                    <td>
                      <Badge variant={badge.variant}>{badge.label}</Badge>
                    </td>
                    <td className="mono">{c.path}</td>
                    <td className="mono">{fmtGiB(c.size_mib)}</td>
                    <td className="meta">{c.reason}</td>
                  </tr>
                );
              })}
              {storage.candidates.length === 0 && (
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
  );
}
