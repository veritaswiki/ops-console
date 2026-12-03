import { useState } from "react";
import { triggerSpinProbe } from "../api.ts";
import { Badge, KpiCard } from "../components/Primitives.tsx";
import type { KeepaliveReport, SpinProbeResult } from "../types.ts";

export function KeepaliveView({
  keepalive,
  spinOverride,
  onSpinResult,
  onAuthError,
}: {
  keepalive: KeepaliveReport;
  spinOverride: SpinProbeResult | null;
  onSpinResult: (result: SpinProbeResult) => void;
  onAuthError: (message: string) => void;
}) {
  const [spinning, setSpinning] = useState(false);
  const [probeErr, setProbeErr] = useState<string | null>(null);

  const activeSpin = spinOverride ?? keepalive.last_spin_probe;

  const handleRunProbe = async () => {
    setSpinning(true);
    setProbeErr(null);
    try {
      const res = await triggerSpinProbe();
      onSpinResult(res);
    } catch (e: unknown) {
      const msg = e instanceof Error ? e.message : String(e);
      if (typeof e === "object" && e !== null && "unauthorized" in e && (e as { unauthorized: boolean }).unauthorized) {
        onAuthError(msg);
      } else {
        setProbeErr(msg);
      }
    } finally {
      setSpinning(false);
    }
  };

  return (
    <div className="card">
      <h2>
        <span>Cloud Host Keepalive & CPU Throttle Guard</span>
        <button className="btn" onClick={handleRunProbe} disabled={spinning}>
          {spinning ? "Probing (1s)…" : "Run 1s Read-Only Spin Probe"}
        </button>
      </h2>

      {probeErr && (
        <div className="error-text" role="alert">
          Spin probe failed: {probeErr}
        </div>
      )}

      <div className="kpi-grid">
        <KpiCard
          label="Remote Keepalive"
          value={
            <Badge
              variant={
                !keepalive.enabled
                  ? "unknown"
                  : keepalive.remote_active
                    ? "ok"
                    : "critical"
              }
            >
              {keepalive.enabled ? keepalive.status_text : "DISABLED"}
            </Badge>
          }
          sub={`${keepalive.remote_host || "—"} (${keepalive.remote_service || "—"})`}
        />
        <KpiCard
          label="7d Unthrottle Triggers"
          value={keepalive.recent_triggers}
          sub="Level-2 unthrottle events"
        />
        <KpiCard
          label="Live CPU Steal"
          value={`${keepalive.local_steal_pct.toFixed(1)}%`}
          sub={keepalive.throttled_suspected ? "THROTTLED SUSPECTED" : "Normal"}
        />
      </div>

      {activeSpin && (
        <div className="card">
          <h2>Last 1s Spin Probe Result</h2>
          <div className="meta">
            wall={activeSpin.wall_ms}ms · cpu={activeSpin.cpu_ms}ms · ratio=
            <strong>{activeSpin.ratio_pct.toFixed(1)}%</strong> · steal=
            {activeSpin.steal_pct.toFixed(1)}% · verdict={" "}
            <Badge variant={activeSpin.throttled ? "critical" : "ok"}>
              {activeSpin.throttled ? "THROTTLED" : "FULL SPEED"}
            </Badge>
          </div>
        </div>
      )}
    </div>
  );
}
