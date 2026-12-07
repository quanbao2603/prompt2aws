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
