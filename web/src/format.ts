import type {
  ExposureKind,
  LogScope,
  ServiceStatus,
  Severity,
  StorageCandidate,
} from "./types.ts";

export type BadgeVariant = Severity | "info";

export interface KnownLogUnit {
  unit: string;
  scope: LogScope;
}

export function fmtUptime(secs: number): string {
  const safeSecs = Math.max(0, Math.floor(secs));
  const d = Math.floor(safeSecs / 86400);
  const h = Math.floor((safeSecs % 86400) / 3600);
  return d > 0
    ? `${d}d ${h}h`
    : `${h}h ${Math.floor((safeSecs % 3600) / 60)}m`;
}

export function fmtGiB(mib: number): string {
  return mib >= 1024 ? `${(mib / 1024).toFixed(1)} GiB` : `${mib} MiB`;
}

export function computeMemPct(usedMib: number, totalMib: number): number {
  if (totalMib <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((usedMib / totalMib) * 100)));
}

export function exposurePresentation(exposure: ExposureKind): {
  variant: BadgeVariant;
  label: string;
} {
  switch (exposure) {
    case "funnel_public":
      return { variant: "warn", label: "PUBLIC FUNNEL" };
    case "tailnet_only":
      return { variant: "ok", label: "TAILNET ONLY" };
    case "loopback":
      return { variant: "info", label: "LOOPBACK" };
    case "all_interfaces":
      return { variant: "critical", label: "ALL INTERFACES" };
  }
}

export function storageCandidateBadge(candidate: StorageCandidate): {
  variant: BadgeVariant;
  label: string;
} {
  const variant: BadgeVariant = candidate.protected
    ? "info"
    : candidate.tier === "A"
      ? "ok"
      : "warn";
  const label = candidate.protected
    ? `TIER ${candidate.tier} · PROTECTED`
    : `TIER ${candidate.tier}`;
  return { variant, label };
}

export function deriveKnownLogUnits(
  services: ServiceStatus[]
): KnownLogUnit[] {
  const seen = new Set<string>();
  const items: KnownLogUnit[] = [];

  const pushUnique = (unit: string, scope: LogScope) => {
    const clean = unit.trim().replace(/\.service$/, "");
    if (!clean) return;
    const key = `${scope}:${clean}`;
    if (seen.has(key)) return;
    seen.add(key);
    items.push({ unit: clean, scope });
  };

  for (const svc of services) {
    if (svc.scope === "system" || svc.scope === "user") {
      pushUnique(svc.name, svc.scope);
    }
  }
  pushUnique("tailscaled", "system");
  pushUnique("ssh", "system");
  return items;
}
