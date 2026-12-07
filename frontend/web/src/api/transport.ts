/**
 * Pure transport abstraction (`TransportPort`) decoupled from HTTP/Tauri specifics,
 * plus shared error/timeout primitives and runtime detection (`AGENTS.md` §3, §10).
 */

import type { AiProgressEvent, SseEnvelope } from "./types";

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
  onStatusChange?: (connected: boolean) => void;
}

export interface TransportPort {
  requestJson<T>(path: string, init?: TransportRequestInit): Promise<T>;
  requestArrayBuffer?(path: string, init?: TransportRequestInit): Promise<ArrayBuffer>;
  fetchIconDataUrl(assetPath: string): Promise<string | null>;
  invalidateIcons?(): void;
  subscribeEvents?(
    onEvent: (envelope: SseEnvelope) => void,
    options?: SseSubscriptionOptions
  ): () => void;
}

export function isTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    Boolean((window as { __TAURI_INTERNALS__?: { invoke?: unknown } }).__TAURI_INTERNALS__?.invoke)
  );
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
  transport: TransportPort,
  path: string,
  body?: unknown,
  init?: TransportRequestInit
): Promise<T> =>
  transport.requestJson<T>(path, {
    ...init,
    method: "POST",
    ...(body !== undefined ? { body: JSON.stringify(body) } : {})
  });
