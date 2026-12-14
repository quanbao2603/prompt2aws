import { afterEach, describe, expect, it, vi } from "vitest";

import { HttpTransport } from "./httpTransport";
import { subscribeSseEvents } from "./sseClient";

afterEach(() => {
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
});
