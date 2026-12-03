import type {
  LogScope,
  LogsResponse,
  OpsSnapshot,
  SpinProbeResult,
  TimeseriesPoint,
} from "./types.ts";

const TOKEN_STORAGE_KEY = "ops_console_api_token";

export class ApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }

  get unauthorized(): boolean {
    return this.status === 401;
  }

  get warmingUp(): boolean {
    return this.status === 503;
  }
}

let memoryTokenFallback = "";

export function getApiToken(): string {
  try {
    if (typeof sessionStorage !== "undefined") {
      return sessionStorage.getItem(TOKEN_STORAGE_KEY) ?? "";
    }
  } catch {
    // Ignore storage access errors in restricted contexts.
  }
  return memoryTokenFallback;
}

export function setApiToken(token: string): void {
  const clean = token.trim();
  memoryTokenFallback = clean;
  try {
    if (typeof sessionStorage !== "undefined") {
      if (clean) {
        sessionStorage.setItem(TOKEN_STORAGE_KEY, clean);
      } else {
        sessionStorage.removeItem(TOKEN_STORAGE_KEY);
      }
    }
  } catch {
    // Ignore storage access errors in restricted contexts.
  }
}

export async function apiFetch<T>(
  path: string,
  init: RequestInit = {},
  fetchImpl: typeof fetch = fetch
): Promise<T> {
  const headers = new Headers(init.headers);
  const token = getApiToken();
  if (token && !headers.has("Authorization")) {
    headers.set("Authorization", `Bearer ${token}`);
  }

  const resp = await fetchImpl(path, { ...init, headers });
  if (!resp.ok) {
    const bodyText = (await resp.text().catch(() => "")).trim();
    throw new ApiError(resp.status, bodyText || `HTTP ${resp.status}`);
  }
  return (await resp.json()) as T;
}

export function fetchSnapshot(
  fetchImpl: typeof fetch = fetch
): Promise<OpsSnapshot> {
  return apiFetch<OpsSnapshot>("/api/snapshot", {}, fetchImpl);
}

export function fetchTimeseries(
  limit = 120,
  fetchImpl: typeof fetch = fetch
): Promise<TimeseriesPoint[]> {
  return apiFetch<TimeseriesPoint[]>(
    `/api/timeseries?limit=${encodeURIComponent(String(limit))}`,
    {},
    fetchImpl
  );
}

export function fetchUnitLogs(
  unit: string,
  scope: LogScope,
  lines = 120,
  fetchImpl: typeof fetch = fetch
): Promise<LogsResponse> {
  const params = new URLSearchParams({
    unit: unit.trim(),
    scope,
    lines: String(lines),
  });
  return apiFetch<LogsResponse>(`/api/logs?${params.toString()}`, {}, fetchImpl);
}

export function triggerSpinProbe(
  fetchImpl: typeof fetch = fetch
): Promise<SpinProbeResult> {
  return apiFetch<SpinProbeResult>(
    "/api/keepalive/spin-probe",
    { method: "POST" },
    fetchImpl
  );
}
