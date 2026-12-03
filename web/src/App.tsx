import { useCallback, useEffect, useState } from "react";
import {
  ApiError,
  fetchSnapshot,
  getApiToken,
  setApiToken,
} from "./api.ts";
import {
  AuthGateCard,
  Badge,
  SignalsCard,
} from "./components/Primitives.tsx";
import { fmtUptime } from "./format.ts";
import type { OpsSnapshot, SpinProbeResult } from "./types.ts";
import { FleetView } from "./views/FleetView.tsx";
import { KeepaliveView } from "./views/KeepaliveView.tsx";
import { LogsSnapshotView } from "./views/LogsSnapshotView.tsx";
import { ServicesExposureView } from "./views/ServicesExposureView.tsx";
import { StorageView } from "./views/StorageView.tsx";

type TabId = "fleet" | "services" | "keepalive" | "storage" | "logs";

const TABS: ReadonlyArray< readonly [TabId, string] > = [
  ["fleet", "1. Fleet & Host"],
  ["services", "2. Services & Exposure"],
  ["keepalive", "3. Keepalive & Steal"],
  ["storage", "4. Storage Governance"],
  ["logs", "5. Logs & Snapshot"],
];

export function App() {
  const [tab, setTab] = useState<TabId>("fleet");
  const [snap, setSnap] = useState<OpsSnapshot | null>(null);
  const [pollErr, setPollErr] = useState<string | null>(null);
  const [authRequired, setAuthRequired] = useState(false);
  const [hasToken, setHasToken] = useState(() => Boolean(getApiToken()));
  const [spinResult, setSpinResult] = useState<SpinProbeResult | null>(null);

  const loadSnapshot = useCallback(async () => {
    try {
      const data = await fetchSnapshot();
      setSnap(data);
      if (data.keepalive.last_spin_probe) {
        setSpinResult(data.keepalive.last_spin_probe);
      }
      setAuthRequired(false);
      setPollErr(null);
    } catch (e: unknown) {
      if (e instanceof ApiError && e.unauthorized) {
        setAuthRequired(true);
        setPollErr(hasToken ? "Token rejected by server (HTTP 401)." : null);
        return;
      }
      setPollErr(e instanceof Error ? e.message : String(e));
    }
  }, [hasToken]);

  useEffect(() => {
    void loadSnapshot();
    const timer = setInterval(() => {
      void loadSnapshot();
    }, 15_000);
    return () => clearInterval(timer);
  }, [loadSnapshot]);

  const handleUnlock = (token: string) => {
    setApiToken(token);
    setHasToken(true);
    setAuthRequired(false);
    setPollErr(null);
    void loadSnapshot();
  };

  const handleLock = () => {
    setApiToken("");
    setHasToken(false);
    setSnap(null);
    setAuthRequired(true);
  };

  const handleAuthError = (message: string) => {
    setAuthRequired(true);
    setPollErr(message);
  };

  if (authRequired) {
    return (
      <AuthGateCard errorMessage={pollErr} onSubmitToken={handleUnlock} />
    );
  }

  if (pollErr && !snap) {
    return (
      <div className="shell">
        <div className="card" role="alert">
          <h2>Ops Console — Connection Error</h2>
          <p className="meta">{pollErr}</p>
          <button className="btn" onClick={() => void loadSnapshot()}>
            Retry Now
          </button>
        </div>
      </div>
    );
  }

  if (!snap) {
    return (
      <div className="shell">
        <div className="meta" aria-live="polite">
          Loading live snapshot…
        </div>
      </div>
    );
  }

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand">
          <h1>Ops Console</h1>
          <Badge variant={snap.overall}>{snap.overall.toUpperCase()}</Badge>
          <Badge variant="info">v{snap.version}</Badge>
          {snap.read_only && <Badge variant="ok">READ-ONLY</Badge>}
        </div>
        <div className="topbar-right">
          <div className="meta">
            {snap.host.hostname} · up {fmtUptime(snap.host.uptime_secs)} ·{" "}
            {new Date(snap.generated_at).toLocaleTimeString()}
          </div>
          {hasToken && (
            <button className="btn" onClick={handleLock}>
              Clear Token
            </button>
          )}
        </div>
      </header>

      {pollErr && (
        <div className="notice-banner" role="status" aria-live="polite">
          <span className="meta">
            Refresh degraded ({pollErr}) — showing last verified snapshot.
          </span>
          <button className="btn" onClick={() => void loadSnapshot()}>
            Retry
          </button>
        </div>
      )}

      <nav className="tabs" role="tablist" aria-label="Ops Console views">
        {TABS.map(([id, label]) => (
          <button
            key={id}
            role="tab"
            aria-selected={tab === id}
            className={`tab ${tab === id ? "active" : ""}`}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </nav>

      <SignalsCard alerts={snap.alerts} />

      {tab === "fleet" && (
        <FleetView
          host={snap.host}
          fleet={snap.fleet}
          services={snap.services}
        />
      )}

      {tab === "services" && (
        <ServicesExposureView
          services={snap.services}
          network={snap.network}
        />
      )}

      {tab === "keepalive" && (
        <KeepaliveView
          keepalive={snap.keepalive}
          spinOverride={spinResult}
          onSpinResult={(res) => {
            setSpinResult(res);
            void loadSnapshot();
          }}
          onAuthError={handleAuthError}
        />
      )}

      {tab === "storage" && <StorageView storage={snap.storage} />}

      {tab === "logs" && (
        <LogsSnapshotView snapshot={snap} onAuthError={handleAuthError} />
      )}
    </div>
  );
}
