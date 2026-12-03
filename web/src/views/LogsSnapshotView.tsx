import { useMemo, useState } from "react";
import { ApiError, fetchUnitLogs } from "../api.ts";
import { deriveKnownLogUnits } from "../format.ts";
import type { LogScope, OpsSnapshot } from "../types.ts";

export function LogsSnapshotView({
  snapshot,
  onAuthError,
}: {
  snapshot: OpsSnapshot;
  onAuthError: (message: string) => void;
}) {
  const knownUnits = useMemo(
    () => deriveKnownLogUnits(snapshot.services.services),
    [snapshot.services.services]
  );

  const [logUnit, setLogUnit] = useState(
    () => knownUnits[0]?.unit ?? "tailscaled"
  );
  const [logScope, setLogScope] = useState<LogScope>(
    () => knownUnits[0]?.scope ?? "system"
  );
  const [loadingLogs, setLoadingLogs] = useState(false);
  const [logLines, setLogLines] = useState<string[] | null>(null);
  const [logErr, setLogErr] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  const handleUnitChange = (value: string) => {
    setLogUnit(value);
    const matched = knownUnits.find((u) => u.unit === value.trim());
    if (matched) {
      setLogScope(matched.scope);
    }
  };

  const handleFetchLogs = async () => {
    setLoadingLogs(true);
    setLogErr(null);
    try {
      const data = await fetchUnitLogs(logUnit, logScope, 120);
      setLogLines(data.lines);
    } catch (e: unknown) {
      if (e instanceof ApiError && e.unauthorized) {
        onAuthError(e.message);
        return;
      }
      setLogErr(e instanceof Error ? e.message : String(e));
      setLogLines(null);
    } finally {
      setLoadingLogs(false);
    }
  };

  const formattedSnapshot = useMemo(
    () => JSON.stringify(snapshot, null, 2),
    [snapshot]
  );

  const handleCopySnapshot = async () => {
    try {
      await navigator.clipboard.writeText(formattedSnapshot);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard API may be unavailable over plain HTTP on non-loopback origins.
    }
  };

  return (
    <>
      <div className="card">
        <h2>Allowlisted Journald Logs (Auto-Redacted)</h2>
        <div className="controls">
          <input
            list="ops-known-units"
            value={logUnit}
            onChange={(e) => handleUnitChange(e.target.value)}
            placeholder="unit name (e.g. tailscaled)"
            aria-label="Systemd unit name"
          />
          <datalist id="ops-known-units">
            {knownUnits.map((u) => (
              <option key={`${u.scope}:${u.unit}`} value={u.unit}>
                {u.scope}
              </option>
            ))}
          </datalist>
          <select
            value={logScope}
            onChange={(e) => setLogScope(e.target.value as LogScope)}
            aria-label="Systemd unit scope"
          >
            <option value="system">system</option>
            <option value="user">user</option>
          </select>
          <button
            className="btn"
            onClick={handleFetchLogs}
            disabled={loadingLogs || !logUnit.trim()}
          >
            {loadingLogs ? "Fetching…" : "Fetch Logs"}
          </button>
        </div>
        {logErr && (
          <div className="error-text" role="alert">
            {logErr}
          </div>
        )}
        <div className="log-box">
          {logLines == null
            ? "Click Fetch Logs to inspect an allowlisted unit."
            : logLines.length > 0
              ? logLines.join("\n")
              : "(No journal entries returned for this unit.)"}
        </div>
      </div>

      <div className="card">
        <h2>
          <span>AI Agent Snapshot (`GET /api/snapshot`)</span>
          <button className="btn" onClick={handleCopySnapshot}>
            {copied ? "Copied" : "Copy JSON"}
          </button>
        </h2>
        <div className="log-box">{formattedSnapshot}</div>
      </div>
    </>
  );
}
