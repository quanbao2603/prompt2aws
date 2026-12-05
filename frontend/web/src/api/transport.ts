/**
 * Pure transport abstraction (`TransportPort`) decoupled from HTTP/Tauri specifics,
 * plus shared error/timeout primitives and runtime detection (`AGENTS.md` §3, §10).
 */

import type { AiProgressEvent, SseEnvelope } from "./types";

export const CRUD_TIMEOUT_MS = 15_000;
export const LONG_TIMEOUT_MS = 120_000;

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

export interface TransportRequestInit extends RequestInit {
  timeoutMs?: number;
  includeJsonContentType?: boolean;
}

export interface SseSubscriptionOptions {
  onAiProgress?: (event: AiProgressEvent) => void;
}

export interface TransportPort {
  requestJson<T>(path: string, init?: TransportRequestInit): Promise<T>;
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
