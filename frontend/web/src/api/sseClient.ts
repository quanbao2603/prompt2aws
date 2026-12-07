/**
 * Authenticated `/api/v1/events` SSE client with `X-P2A-Token` header auth
 * and bounded exponential reconnect backoff with jitter.
 */

import type { SseSubscriptionOptions, TransportPort } from "./transport";
import type { AiProgressEvent, SseEnvelope } from "./types";

export type { SseSubscriptionOptions };

const INITIAL_BACKOFF_MS = 1_000;
const MAX_BACKOFF_MS = 30_000;

interface HttpHeaderCapableTransport extends TransportPort {
  readonly baseUrl: string;
  headers(includeJsonContentType?: boolean): Record<string, string>;
}

function isHttpCapable(transport: TransportPort): transport is HttpHeaderCapableTransport {
  const candidate = transport as Partial<HttpHeaderCapableTransport>;
  return typeof candidate.baseUrl === "string" && typeof candidate.headers === "function";
}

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
    const hasEnvelopeData =
      typeof parsed.event === "string" &&
      parsed.data !== null &&
      typeof parsed.data === "object" &&
      !Array.isArray(parsed.data);
    const envelope: SseEnvelope = hasEnvelopeData
      ? {
          schema_version: typeof parsed.schema_version === "number" ? parsed.schema_version : 1,
          event: parsed.event as string,
          data: parsed.data as Record<string, unknown>
        }
      : {
          schema_version: typeof parsed.schema_version === "number" ? parsed.schema_version : 1,
          event: (typeof parsed.event === "string" && parsed.event) || sseEvent || "message",
          data: parsed
        };
    onEvent(envelope);
    if (envelope.event === "ai_progress" && options?.onAiProgress) {
      options.onAiProgress(envelope.data as unknown as AiProgressEvent);
    }
  } catch {
    // Ignore keep-alive / heartbeat frames.
  }
}

export function subscribeSseEvents(
  transport: TransportPort,
  onEvent: (envelope: SseEnvelope) => void,
  options?: SseSubscriptionOptions
): () => void {
  if (transport.subscribeEvents) {
    return transport.subscribeEvents(onEvent, options);
  }
  if (!isHttpCapable(transport)) {
    return () => undefined;
  }

  let active = true;
  let controller: AbortController | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let backoffMs = INITIAL_BACKOFF_MS;

  const scheduleReconnect = () => {
    if (!active) return;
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
    if (!active) return;
    controller = new AbortController();
    try {
      const res = await fetch(`${transport.baseUrl}/api/v1/events`, {
        headers: {
          ...transport.headers(false),
          Accept: "text/event-stream"
        },
        signal: controller.signal
      });
      if (!active) return;
      if (!res.ok || !res.body) {
        scheduleReconnect();
        return;
      }

      backoffMs = INITIAL_BACKOFF_MS;
      options?.onStatusChange?.(true);
      const reader = res.body.getReader();
      const decoder = new TextDecoder();
      let buffer = "";

      while (active) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        const frames = buffer.split(/\r?\n\r?\n/);
        buffer = frames.pop() ?? "";
        for (const frame of frames) {
          parseSseFrames(frame, onEvent, options);
        }
      }
      if (active) {
        scheduleReconnect();
      }
    } catch {
      if (active) {
        scheduleReconnect();
      }
    }
  };

  void connect();

  return () => {
    active = false;
    if (retryTimer !== null) {
      clearTimeout(retryTimer);
      retryTimer = null;
    }
    controller?.abort();
  };
}
