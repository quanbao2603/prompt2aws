import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, HttpTransport } from "./httpTransport";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("HttpTransport session token rotation & refresh lifecycle (R17-C2)", () => {
  it("captures X-P2A-Session-Rotated header in RAM and sends updated X-P2A-Token without touching browser storage", async () => {
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);
    vi.stubGlobal("sessionStorage", storageSpy);

    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers({ "X-P2A-Session-Rotated": "tok-rotated-2" }),
        json: async () => ({ status: "ok" })
      })
      .mockResolvedValueOnce({
        ok: true,
        status: 200,
        headers: new Headers(),
        json: async () => ({ documents: [] })
      });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-initial-1");
    await transport.requestJson("/api/v1/health");
    expect(transport.headers()["X-P2A-Token"]).toBe("tok-rotated-2");

    await transport.requestJson("/api/v1/documents");
    expect(fetchMock).toHaveBeenNthCalledWith(
      2,
      "http://127.0.0.1:47831/api/v1/documents",
      expect.objectContaining({
        headers: expect.objectContaining({ "X-P2A-Token": "tok-rotated-2" })
      })
    );
    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();
    transport.dispose();
  });

  it("deduplicates concurrent 401 SECURITY_TOKEN_INVALID errors into one single-flight POST /api/v1/session/refresh and retries once", async () => {
    let refreshCount = 0;
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      const hdrs = (init?.headers ?? {}) as Record<string, string>;
      if (url.endsWith("/api/v1/session/refresh")) {
        refreshCount += 1;
        expect(init?.method).toBe("POST");
        expect(hdrs["X-P2A-Token"]).toBe("tok-stale");
        return {
          ok: true,
          status: 200,
          headers: new Headers({ "X-P2A-Session-Rotated": "tok-fresh-9" }),
          json: async () => ({ api_token: "tok-fresh-9", expires_at_unix: 1999999999 })
        };
      }
      if (hdrs["X-P2A-Token"] === "tok-stale") {
        return {
          ok: false,
          status: 401,
          statusText: "Unauthorized",
          headers: new Headers(),
          json: async () => ({ code: "SECURITY_TOKEN_INVALID", message: "expired" })
        };
      }
      return {
        ok: true,
        status: 200,
        headers: new Headers(),
        json: async () => ({ path: url, tokenUsed: hdrs["X-P2A-Token"] })
      };
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-stale");
    const [a, b] = await Promise.all([
      transport.requestJson<{ path: string; tokenUsed: string }>("/api/v1/health"),
      transport.requestJson<{ path: string; tokenUsed: string }>("/api/v1/documents")
    ]);

    expect(refreshCount).toBe(1);
    expect(a.tokenUsed).toBe("tok-fresh-9");
    expect(b.tokenUsed).toBe("tok-fresh-9");
    expect(transport.headers()["X-P2A-Token"]).toBe("tok-fresh-9");
    transport.dispose();
  });

  it("throws SESSION_EXPIRED reload error when /api/v1/session/refresh fails beyond grace", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: false,
      status: 401,
      statusText: "Unauthorized",
      headers: new Headers(),
      json: async () => ({ code: "SECURITY_TOKEN_INVALID", message: "expired beyond grace" })
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-dead");
    await expect(transport.requestJson("/api/v1/health")).rejects.toMatchObject({
      name: "ApiClientError",
      status: 401,
      code: "SESSION_EXPIRED"
    } satisfies Partial<ApiClientError>);

    // Exactly 1 initial request + 1 refresh attempt (never infinite retry).
    expect(fetchMock).toHaveBeenCalledTimes(2);
    expect(fetchMock.mock.calls[1]?.[0]).toBe("http://127.0.0.1:47831/api/v1/session/refresh");
    transport.dispose();
  });

  it("performs proactive refresh on 10h timer and >=8h visibilitychange before 12h expiry (W-P0-3)", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-14T00:00:00Z"));
    let seq = 0;
    const fetchMock = vi.fn(async (url: string) => {
      if (url.endsWith("/api/v1/session/refresh")) {
        seq += 1;
        return {
          ok: true,
          status: 200,
          headers: new Headers(),
          json: async () => ({ api_token: `tok-proactive-${seq}` })
        };
      }
      return {
        ok: true,
        status: 200,
        headers: new Headers(),
        json: async () => ({ ok: true })
      };
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-boot");
    await vi.advanceTimersByTimeAsync(10 * 3600 * 1000 + 100);
    expect(transport.getSessionToken()).toBe("tok-proactive-1");

    await vi.advanceTimersByTimeAsync(8 * 3600 * 1000 + 100);
    Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.waitFor(() => {
      expect(transport.getSessionToken()).toBe("tok-proactive-2");
    });
    transport.dispose();
    vi.useRealTimers();
  });
});
