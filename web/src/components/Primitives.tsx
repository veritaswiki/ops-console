import { type FormEvent, type ReactNode, useState } from "react";
import type { BadgeVariant } from "../format.ts";
import type { AlertItem } from "../types.ts";

export function Badge({
  variant,
  children,
}: {
  variant: BadgeVariant;
  children: ReactNode;
}) {
  return <span className={`badge ${variant}`}>{children}</span>;
}

export function KpiCard({
  label,
  value,
  sub,
  children,
}: {
  label: ReactNode;
  value: ReactNode;
  sub?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="card">
      <div className="kpi-label">{label}</div>
      <div className="kpi-value">{value}</div>
      {sub != null && <div className="kpi-sub">{sub}</div>}
      {children}
    </div>
  );
}

export function SignalsCard({ alerts }: { alerts: AlertItem[] }) {
  if (alerts.length === 0) return null;
  return (
    <div className="card" role="region" aria-label="Active Signals">
      <h2>Active Signals ({alerts.length})</h2>
      <div className="signal-list">
        {alerts.map((a) => (
          <div key={a.id} className="signal-row">
            <Badge variant={a.severity}>{a.severity.toUpperCase()}</Badge>
            <strong>{a.title}</strong>
            <span className="meta">{a.detail}</span>
          </div>
        ))}
      </div>
    </div>
  );
}

export function AuthGateCard({
  errorMessage,
  onSubmitToken,
}: {
  errorMessage: string | null;
  onSubmitToken: (token: string) => void;
}) {
  const [draft, setDraft] = useState("");

  const handleSubmit = (e: FormEvent) => {
    e.preventDefault();
    if (!draft.trim()) return;
    onSubmitToken(draft.trim());
  };

  return (
    <div className="shell">
      <div className="card">
        <h2>Ops Console — Bearer Token Required</h2>
        <p className="meta">
          This control plane requires <code>OPS_API_TOKEN</code> Bearer
          authentication. Your token is kept only in browser{" "}
          <code>sessionStorage</code> for this tab.
        </p>
        {errorMessage && (
          <div className="error-text" role="alert">
            {errorMessage}
          </div>
        )}
        <form className="controls" onSubmit={handleSubmit}>
          <input
            type="password"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="Enter OPS_API_TOKEN"
            aria-label="API Bearer token"
            autoComplete="off"
          />
          <button className="btn" type="submit" disabled={!draft.trim()}>
            Unlock Console
          </button>
        </form>
      </div>
    </div>
  );
}
