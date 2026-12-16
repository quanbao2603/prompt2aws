/**
 * Authenticated `/api/v1/events` SSE client with `X-P2A-Token` header auth,
 * shared session rotation sync, terminal 401 detection, and bounded exponential
 * reconnect backoff with jitter (`W-P0-3`).
 */

import type { SseSessionBridge, SseSubscriptionOptions } from "./transport";
import type { AiDeltaEvent, AiProgressEvent, SseEnvelope } from "./types";

export type { SseSessionBridge, SseSubscriptionOptions };

const INITIAL_BACKOFF_MS = 1_000;
const MAX_BACKOFF_MS = 30_000;

function parseSseFrames(
  chunk: string,
  onEvent: (envelope: SseEnvelope) => void,
  options?: SseSubscriptionOptions
): void {
  const lines = chunk.split(/\r?\n/);
  let sseEvent = "";
  const dataLines: string[] = [];
  for (const line of lines) {
    if (line.startsWith("event:")) {
      sseEvent = line.slice(6).trim();
    } else if (line.startsWith("data:")) {
      dataLines.push(line.slice(5).trim());
    }
  }
  if (dataLines.length === 0) return;

  try {
    const parsed = JSON.parse(dataLines.join("\n")) as Record<string, unknown>;
    const hasEnv = typeof parsed.event === "string" && parsed.data !== null && typeof parsed.data === "object" && !Array.isArray(parsed.data);
    const envelope: SseEnvelope = {
      schema_version: typeof parsed.schema_version === "number" ? parsed.schema_version : 1,
      event: hasEnv ? (parsed.event as string) : (typeof parsed.event === "string" && parsed.event) || sseEvent || "message",
      data: (hasEnv ? parsed.data : parsed) as Record<string, unknown>
    };
    onEvent(envelope);
    if (envelope.event === "ai_progress") options?.onAiProgress?.(envelope.data as unknown as AiProgressEvent);
    else if (envelope.event === "ai_delta") options?.onAiDelta?.(envelope.data as unknown as AiDeltaEvent);
  } catch {
    // Ignore keep-alive / heartbeat frames.
  }
}

export function subscribeSseEvents(
  bridge: SseSessionBridge,
  onEvent: (envelope: SseEnvelope) => void,
  options?: SseSubscriptionOptions
): () => void {
  let closed = false;
  let controller: AbortController | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let backoffMs = INITIAL_BACKOFF_MS;
  let retried401Once = false;

  const scheduleReconnect = () => {
    if (closed) return;
    options?.onStatusChange?.(false);
    const jitter = 0.7 + Math.random() * 0.6;
    const delay = Math.min(MAX_BACKOFF_MS, Math.round(backoffMs * jitter));
    backoffMs = Math.min(MAX_BACKOFF_MS, backoffMs * 2);
    retryTimer = setTimeout(() => {
      retryTimer = null;
      void connect();
    }, delay);
  };

  const connect = async () => {
    if (closed) return;
    controller = new AbortController();
    const requestHeaders = bridge.getSseHeaders();
    const tokenUsed = bridge.getSessionToken() || requestHeaders["X-P2A-Token"] || "";
    try {
      const res = await fetch(`${bridge.baseUrl}/api/v1/events`, {
        headers: {
          ...requestHeaders,
          Accept: "text/event-stream"
        },
        signal: controller.signal
      });
      if (closed) return;
      const rotated = res.headers?.get?.("X-P2A-Session-Rotated")?.trim();
      if (rotated) bridge.updateSessionToken(rotated);

      if (res.status === 401) {
        if (!retried401Once) {
          retried401Once = true;
          const latestToken = bridge.getSessionToken();
          if (latestToken && latestToken !== tokenUsed) {
            backoffMs = INITIAL_BACKOFF_MS;
            void connect();
            return;
          }
          const refreshed = await bridge.tryRefreshSession(controller.signal).catch(() => false);
          if (closed) return;
          if (refreshed) {
            backoffMs = INITIAL_BACKOFF_MS;
            void connect();
            return;
          }
        }
        closed = true;
        options?.onStatusChange?.(false);
        options?.onSessionExpired?.();
        return;
      }

      if (!res.ok || !res.body) {
        scheduleReconnect();
        return;
      }

      retried401Once = false;
      backoffMs = INITIAL_BACKOFF_MS;
      options?.onStatusChange?.(true);
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      while (!closed) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const frames = buffer.split(/\r?\n\r?\n/);
        buffer = frames.pop() ?? "";
        for (const frame of frames) parseSseFrames(frame, onEvent, options);
      }
      if (!closed) scheduleReconnect();
    } catch {
      if (!closed) scheduleReconnect();
    }
  };

  void connect();

  return () => {
    closed = true;
    if (retryTimer !== null) {
      clearTimeout(retryTimer);
      retryTimer = null;
    }
    controller?.abort();
    controller = null;
  };
}
