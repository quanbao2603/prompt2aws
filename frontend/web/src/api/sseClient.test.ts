import React, { StrictMode, useEffect } from "react";
import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { HttpTransport, PROACTIVE_REFRESH_MS } from "./httpTransport";
import { subscribeSseEvents } from "./sseClient";
import type { SseSessionBridge } from "./transport";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

describe("subscribeSseEvents session rotation and 401 termination (W-P0-3)", () => {
  it("syncs X-P2A-Session-Rotated from SSE response headers into HttpTransport", async () => {
    const stream = new ReadableStream({
      start(controller) {
        controller.enqueue(
          new TextEncoder().encode(
            'event: connected\ndata: {"schema_version":1,"event":"connected","data":{"api_version":"1"}}\n\n'
          )
        );
      }
    });
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      headers: new Headers({ "X-P2A-Session-Rotated": "tok-sse-rotated" }),
      body: stream
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-initial");
    const events: string[] = [];
    const onStatusChange = vi.fn();
    const unsub = subscribeSseEvents(
      transport,
      (ev) => events.push(ev.event),
      { onStatusChange }
    );

    await vi.waitFor(() => {
      expect(events).toContain("connected");
    });
    expect(transport.getSessionToken()).toBe("tok-sse-rotated");
    expect(onStatusChange).toHaveBeenCalledWith(true);
    unsub();
  });

  it("stops retry loop after terminal 401 when refresh fails and fires onSessionExpired", async () => {
    vi.useFakeTimers();
    const fetchMock = vi.fn(async (url: string) => {
      if (url.endsWith("/api/v1/session/refresh")) {
        return {
          ok: false,
          status: 401,
          headers: new Headers(),
          json: async () => ({ code: "SECURITY_TOKEN_INVALID" })
        };
      }
      return {
        ok: false,
        status: 401,
        headers: new Headers(),
        body: null
      };
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-expired");
    const onSessionExpired = vi.fn();
    const onStatusChange = vi.fn();
    const unsub = subscribeSseEvents(transport, vi.fn(), {
      onStatusChange,
      onSessionExpired
    });

    await vi.waitFor(() => {
      expect(onSessionExpired).toHaveBeenCalledTimes(1);
    });
    expect(onStatusChange).toHaveBeenCalledWith(false);
    const callsAfterExpire = fetchMock.mock.calls.length;
    await vi.advanceTimersByTimeAsync(120_000);
    expect(fetchMock.mock.calls.length).toBe(callsAfterExpire);
    unsub();
  });

  it("does not dispose shared HttpTransport on React StrictMode mount -> unmount -> remount cleanup (S0-7)", async () => {
    vi.useFakeTimers();
    const sseSignals: AbortSignal[] = [];
    const fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/api/v1/session/refresh")) {
        return {
          ok: true,
          status: 200,
          headers: new Headers(),
          json: async () => ({ api_token: "tok-refreshed-after-strictmode" })
        };
      }
      if (init?.signal) sseSignals.push(init.signal);
      const stream = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(
            new TextEncoder().encode(
              'event: connected\ndata: {"schema_version":1,"event":"connected","data":{"api_version":"1"}}\n\n'
            )
          );
        }
      });
      return {
        ok: true,
        status: 200,
        headers: new Headers(),
        body: stream
      };
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-initial");
    const disposeSpy = vi.spyOn(transport, "dispose");
    const received: string[] = [];

    function SseHarness() {
      useEffect(() => {
        return subscribeSseEvents(transport, (ev) => received.push(ev.event));
      }, []);
      return null;
    }

    const { unmount } = render(
      React.createElement(StrictMode, null, React.createElement(SseHarness))
    );

    await vi.waitFor(() => {
      expect(sseSignals.length).toBe(2);
    });
    // StrictMode's simulated unmount aborted the first SSE subscription only, never HttpTransport.dispose.
    expect(sseSignals[0].aborted).toBe(true);
    expect(sseSignals[1].aborted).toBe(false);
    expect(disposeSpy).not.toHaveBeenCalled();

    // Shared proactive session token refresh timer on HttpTransport remains alive!
    await vi.advanceTimersByTimeAsync(PROACTIVE_REFRESH_MS + 100);
    await vi.waitFor(() => {
      expect(transport.getSessionToken()).toBe("tok-refreshed-after-strictmode");
    });

    unmount();
    expect(sseSignals[1].aborted).toBe(true);
    expect(disposeSpy).not.toHaveBeenCalled();
    transport.dispose();
  });

  it("supports non-HttpTransport SseSessionBridge substitutability without duck-typing (S1-4)", async () => {
    let token = "bridge-tok-1";
    let fetchAttempt = 0;
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(
          new TextEncoder().encode(
            'event: connected\ndata: {"schema_version":1,"event":"connected","data":{"ok":true}}\n\n'
          )
        );
      }
    });
    const fetchMock = vi.fn(async (_url: string, init?: RequestInit) => {
      fetchAttempt += 1;
      const hdrs = (init?.headers ?? {}) as Record<string, string>;
      if (fetchAttempt === 1) {
        expect(hdrs["X-P2A-Token"]).toBe("bridge-tok-1");
        return { ok: false, status: 401, headers: new Headers(), body: null };
      }
      expect(hdrs["X-P2A-Token"]).toBe("bridge-tok-2");
      return {
        ok: true,
        status: 200,
        headers: new Headers({ "X-P2A-Session-Rotated": "bridge-tok-3" }),
        body: stream
      };
    });
    vi.stubGlobal("fetch", fetchMock);

    // Pure SseSessionBridge implementation with NO HttpTransport class, NO headers(), NO dispose().
    const bridge: SseSessionBridge = {
      baseUrl: "http://127.0.0.1:47831",
      getSseHeaders: () => ({ "X-P2A-Token": token }),
      getSessionToken: () => token,
      updateSessionToken: (next) => {
        token = next;
      },
      tryRefreshSession: vi.fn(async () => {
        token = "bridge-tok-2";
        return true;
      })
    };

    const events: string[] = [];
    const unsub = subscribeSseEvents(bridge, (env) => events.push(env.event));

    await vi.waitFor(() => {
      expect(events).toContain("connected");
    });
    expect(bridge.tryRefreshSession).toHaveBeenCalledTimes(1);
    expect(token).toBe("bridge-tok-3");
    unsub();
  });

  it("delegates HttpTransport.subscribeEvents through SseSessionBridge without calling dispose (S1-4)", async () => {
    const fetchMock = vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      headers: new Headers(),
      body: new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(
            new TextEncoder().encode(
              'event: connected\ndata: {"schema_version":1,"event":"connected","data":{}}\n\n'
            )
          );
        }
      })
    });
    vi.stubGlobal("fetch", fetchMock);

    const transport = new HttpTransport("http://127.0.0.1:47831", "tok-http-sse");
    const disposeSpy = vi.spyOn(transport, "dispose");
    const events: string[] = [];
    const unsub = transport.subscribeEvents((env) => events.push(env.event));

    await vi.waitFor(() => {
      expect(events).toContain("connected");
    });
    unsub();
    expect(disposeSpy).not.toHaveBeenCalled();
    transport.dispose();
  });
});
