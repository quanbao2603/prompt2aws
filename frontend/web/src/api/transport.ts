/**
 * Segregated transport capability ports (`JsonTransportPort`, `BinaryTransportPort`,
 * `EventStreamPort`, `IconTransportPort`, `SseSessionBridge`) plus shared error/timeout primitives.
 */

import type { AiDeltaEvent, AiProgressEvent, SseEnvelope } from "./types";

export const CRUD_TIMEOUT_MS = 15_000;
export const SIMULATION_TIMEOUT_MS = 30_000;
export const DISCOVERY_TIMEOUT_MS = 135_000;
export const AI_REQUEST_TIMEOUT_MS = 360_000;
export const LONG_TIMEOUT_MS = AI_REQUEST_TIMEOUT_MS;

export class ApiClientError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(`${code}: ${message}`);
    this.name = "ApiClientError";
    this.status = status;
    this.code = code;
  }
}

export const REVISION_CONFLICT_CODES: ReadonlySet<string> = new Set([
  "APP_REVISION_CONFLICT",
  "APP_EDIT_GATE_CONFLICT",
  "EDIT_GATE_CONFLICT",
  "PERSISTENCE_CONFLICT",
  "PORT_CONFLICT",
  "PROPOSAL_STALE",
  "CONFLICT"
]);

export const ALREADY_DECIDED_PROPOSAL_CODES: ReadonlySet<string> = new Set([
  "PROPOSAL_ALREADY_COMMITTED",
  "PROPOSAL_ALREADY_DECIDED"
]);

function isApiErrorLike(err: unknown): err is ApiClientError {
  if (err instanceof ApiClientError) return true;
  if (typeof err !== "object" || err === null) return false;
  const candidate = err as { status?: unknown; code?: unknown };
  return typeof candidate.status === "number" && typeof candidate.code === "string";
}

export function isRevisionConflictError(err: unknown): err is ApiClientError {
  return isApiErrorLike(err) && REVISION_CONFLICT_CODES.has(err.code);
}

export function isAlreadyDecidedProposalError(err: unknown): err is ApiClientError {
  return isApiErrorLike(err) && ALREADY_DECIDED_PROPOSAL_CODES.has(err.code);
}

export interface TransportRequestInit extends RequestInit {
  timeoutMs?: number;
  includeJsonContentType?: boolean;
  signal?: AbortSignal;
}

export interface SseSubscriptionOptions {
  onAiProgress?: (event: AiProgressEvent) => void;
  onAiDelta?: (event: AiDeltaEvent) => void;
  onStatusChange?: (connected: boolean) => void;
  onSessionExpired?: () => void;
}

export interface JsonTransportPort {
  requestJson<T>(path: string, init?: TransportRequestInit): Promise<T>;
  isServerReady?(): Promise<boolean>;
  getSessionToken?(): string;
  tryRefreshSession?(signal?: AbortSignal): Promise<boolean>;
}

export interface BinaryTransportPort {
  requestArrayBuffer(path: string, init?: TransportRequestInit): Promise<ArrayBuffer>;
}

export interface EventStreamPort {
  subscribeEvents(
    onEvent: (envelope: SseEnvelope) => void,
    options?: SseSubscriptionOptions
  ): () => void;
}

export interface IconTransportPort {
  fetchIconDataUrl(assetPath: string): Promise<string | null>;
  invalidateIcons?(): void;
}

/**
 * Explicit narrow HTTP SSE session contract implemented by `HttpTransport` and consumed by
 * `sseClient.ts` without runtime duck-typing. Intentionally omits `dispose()` so SSE cleanup
 * can never terminate the shared transport's proactive session-refresh lifecycle (`S0-7`).
 */
export interface SseSessionBridge {
  readonly baseUrl: string;
  getSseHeaders(): Record<string, string>;
  getSessionToken(): string;
  updateSessionToken(token: string): void;
  tryRefreshSession(signal?: AbortSignal): Promise<boolean>;
}

export type TransportPort = JsonTransportPort &
  Partial<BinaryTransportPort> &
  Partial<IconTransportPort> &
  Partial<EventStreamPort>;

export function requireBinaryTransport(
  transport: JsonTransportPort & Partial<BinaryTransportPort>,
  binary?: BinaryTransportPort,
  message = "Binary transport is unsupported"
): BinaryTransportPort {
  if (binary) return binary;
  const requestArrayBuffer = transport.requestArrayBuffer;
  if (typeof requestArrayBuffer === "function") {
    return {
      requestArrayBuffer: (path, init) => requestArrayBuffer.call(transport, path, init)
    };
  }
  throw new ApiClientError(501, "TRANSPORT_BINARY_UNSUPPORTED", message);
}

export const docUrl = (docId: string, sub = "") =>
  `/api/v1/documents/${encodeURIComponent(docId)}${sub}`;

export const cancelError = () =>
  new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");

export function createIconCache(loader: (cleanedPath: string) => Promise<string | null>, max = 500) {
  const cache = new Map<string, string>();
  const inFlight = new Map<string, Promise<string | null>>();
  return {
    fetch(assetPath: string): Promise<string | null> {
      const cleaned = assetPath.replace(/^\/+/, "");
      if (!cleaned) return Promise.resolve(null);
      const hit = cache.get(cleaned);
      if (hit) { cache.delete(cleaned); cache.set(cleaned, hit); return Promise.resolve(hit); }
      const pending = inFlight.get(cleaned);
      if (pending) return pending;
      const p = loader(cleaned).then((url) => {
        if (!url) return null;
        if (cache.size >= max) {
          const oldest = cache.keys().next().value;
          if (oldest !== undefined) cache.delete(oldest);
        }
        cache.set(cleaned, url);
        return url;
      }).catch(() => null).finally(() => { inFlight.delete(cleaned); });
      inFlight.set(cleaned, p);
      return p;
    },
    clear() { cache.clear(); inFlight.clear(); }
  };
}

export const postJson = <T>(
  transport: JsonTransportPort,
  path: string,
  body?: unknown,
  init?: TransportRequestInit
): Promise<T> =>
  transport.requestJson<T>(path, {
    ...init,
    method: "POST",
    ...(body !== undefined ? { body: JSON.stringify(body) } : {})
  });
