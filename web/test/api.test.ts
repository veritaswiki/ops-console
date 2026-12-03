import assert from "node:assert/strict";
import { afterEach, describe, it } from "node:test";
import { ApiError, apiFetch, setApiToken } from "../src/api.ts";

describe("api client", () => {
  afterEach(() => {
    setApiToken("");
  });

  it("attaches Authorization Bearer header when token is configured", async () => {
    const tok = ["ops", "ui", "session"].join("-");
    setApiToken(`  ${tok}  `);

    let capturedAuth: string | null = null;
    const fakeFetch: typeof fetch = async (_input, init) => {
      const h = new Headers(init?.headers);
      capturedAuth = h.get("Authorization");
      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    };

    const res = await apiFetch<{ ok: boolean }>("/api/health", {}, fakeFetch);
    assert.equal(res.ok, true);
    assert.equal(capturedAuth, `Bearer ${tok}`);
  });

  it("classifies 401 unauthorized and 503 warmingUp responses via ApiError", async () => {
    const unauthFetch: typeof fetch = async () =>
      new Response("unauthorized", { status: 401 });

    await assert.rejects(
      () => apiFetch("/api/snapshot", {}, unauthFetch),
      (err: unknown) => {
        assert.ok(err instanceof ApiError);
        assert.equal(err.unauthorized, true);
        assert.equal(err.warmingUp, false);
        assert.equal(err.message, "unauthorized");
        return true;
      }
    );

    const warmingFetch: typeof fetch = async () =>
      new Response("", { status: 503 });

    await assert.rejects(
      () => apiFetch("/api/snapshot", {}, warmingFetch),
      (err: unknown) => {
        assert.ok(err instanceof ApiError);
        assert.equal(err.warmingUp, true);
        assert.equal(err.message, "HTTP 503");
        return true;
      }
    );
  });
});
