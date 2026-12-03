import assert from "node:assert/strict";
import { describe, it } from "node:test";
import {
  computeMemPct,
  deriveKnownLogUnits,
  exposurePresentation,
  fmtGiB,
  fmtUptime,
  storageCandidateBadge,
} from "../src/format.ts";

describe("format helpers", () => {
  it("formats uptime identically to ops_core::telemetry::format_uptime", () => {
    assert.equal(fmtUptime(59), "0h 0m");
    assert.equal(fmtUptime(3661), "1h 1m");
    assert.equal(fmtUptime(90061), "1d 1h");
  });

  it("formats memory thresholds and clamps percentages", () => {
    assert.equal(fmtGiB(458), "458 MiB");
    assert.equal(fmtGiB(1024), "1.0 GiB");
    assert.equal(fmtGiB(7956), "7.8 GiB");
    assert.equal(computeMemPct(0, 0), 0);
    assert.equal(computeMemPct(256, 512), 50);
  });

  it("distinguishes every ExposureKind without mislabeling wildcard binds as tailnet", () => {
    assert.deepEqual(exposurePresentation("funnel_public"), {
      variant: "warn",
      label: "PUBLIC FUNNEL",
    });
    assert.deepEqual(exposurePresentation("tailnet_only"), {
      variant: "ok",
      label: "TAILNET ONLY",
    });
    assert.deepEqual(exposurePresentation("loopback"), {
      variant: "info",
      label: "LOOPBACK",
    });
    assert.deepEqual(exposurePresentation("all_interfaces"), {
      variant: "critical",
      label: "ALL INTERFACES",
    });
  });

  it("derives allowlisted log units from system/user services and skips HTTP probes", () => {
    const units = deriveKnownLogUnits([
      {
        name: "postgresql@16-main",
        scope: "system",
        active: true,
        state: "active",
        memory_mib: 64,
        http_url: null,
        http_code: null,
        latency_ms: null,
      },
      {
        name: "mihomo.service",
        scope: "user",
        active: true,
        state: "active",
        memory_mib: 32,
        http_url: null,
        http_code: null,
        latency_ms: null,
      },
      {
        name: "api-gateway",
        scope: "http",
        active: true,
        state: "HTTP 200",
        memory_mib: null,
        http_url: "http://127.0.0.1:3426/",
        http_code: 200,
        latency_ms: 2,
      },
    ]);

    assert.deepEqual(units, [
      { unit: "postgresql@16-main", scope: "system" },
      { unit: "mihomo", scope: "user" },
      { unit: "tailscaled", scope: "system" },
      { unit: "ssh", scope: "system" },
    ]);
  });

  it("marks protected storage candidates distinctly", () => {
    assert.deepEqual(
      storageCandidateBadge({
        tier: "C",
        path: "/data/primary-repo",
        size_mib: 2048,
        reason: "Active workspace",
        protected: true,
      }),
      { variant: "info", label: "TIER C · PROTECTED" }
    );
  });
});
