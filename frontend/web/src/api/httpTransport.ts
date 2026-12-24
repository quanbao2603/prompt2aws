/**
 * Shared RAM-only HTTP transport for `prompt2aws-server` `/api/v1` endpoints.
 *
 * Security & Resilience invariants (`AGENTS.md` §7.3, §10, §12, §15):
 * - Reads `X-P2A-Token` strictly from volatile memory (`window.__P2A_BOOTSTRAP__`).
 * - Never writes credentials to browser storage and never puts tokens in query strings.
 * - Enforces `AbortController` request timeouts (15s CRUD default, 30s simulation, 135s discovery, 360s AI).
 * - Deduplicates concurrent icon fetches in-flight with a bounded RAM LRU cache.
 * - Performs proactive refresh before 12h session expiry (~10h timer & >=8h visibilitychange, `W-P0-3`).
 */

import { subscribeSseEvents } from "./sseClient";
import {
  AI_REQUEST_TIMEOUT_MS,
  ApiClientError,
  cancelError,
  createIconCache,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  LONG_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS,
  type BinaryTransportPort,
  type EventStreamPort,
  type IconTransportPort,
  type JsonTransportPort,
  type SseSessionBridge,
  type SseSubscriptionOptions,
  type TransportRequestInit
} from "./transport";
import type { SseEnvelope } from "./types";

export {
  AI_REQUEST_TIMEOUT_MS,
  ApiClientError,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  LONG_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS,
  type TransportRequestInit
};

export const PROACTIVE_REFRESH_MS = 10 * 3600 * 1000;
export const VISIBILITY_REFRESH_MS = 8 * 3600 * 1000;

export class HttpTransport
  implements
    JsonTransportPort,
    BinaryTransportPort,
    EventStreamPort,
    IconTransportPort,
    SseSessionBridge
{
  readonly baseUrl: string;
  private sessionToken: string;
  private refreshInFlight: Promise<string | null> | null = null;
  private lastValidatedAtMs: number = Date.now();
  private proactiveTimer: ReturnType<typeof setTimeout> | null = null;
  private visibilityListener: (() => void) | null = null;
  private disposed = false;

  private readonly icons = createIconCache(async (cleaned) => {
    const res = await this.fetchWithTimeout(`/api/v1/catalog/icons/${cleaned.split("/").map(encodeURIComponent).join("/")}`, { includeJsonContentType: false, timeoutMs: CRUD_TIMEOUT_MS });
    if (!res.ok) return null;
    const svg = await res.text();
    return svg.includes("<svg") ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}` : null;
  });

  constructor(baseUrl = "", sessionToken?: string) {
    this.baseUrl = baseUrl.replace(/\/$/, "");
    this.sessionToken =
      sessionToken ??
      (typeof window !== "undefined" ? window.__P2A_BOOTSTRAP__?.token ?? "" : "");
    this.scheduleProactiveRefresh();
    this.attachVisibilityRefresh();
  }

  getSessionToken(): string {
    return this.sessionToken;
  }

  updateSessionToken(token: string): void {
    const trimmed = token.trim();
    if (!trimmed) return;
    this.sessionToken = trimmed;
    this.lastValidatedAtMs = Date.now();
    this.scheduleProactiveRefresh();
  }

  private scheduleProactiveRefresh(): void {
    if (this.proactiveTimer !== null) {
      clearTimeout(this.proactiveTimer);
      this.proactiveTimer = null;
    }
    if (this.disposed || !this.sessionToken) return;
    const t = setTimeout(() => {
      this.proactiveTimer = null;
      if (!this.disposed && this.sessionToken) {
        void this.tryRefreshSession();
      }
    }, PROACTIVE_REFRESH_MS);
    (t as unknown as { unref?: () => void }).unref?.();
    this.proactiveTimer = t;
  }

  private attachVisibilityRefresh(): void {
    if (typeof document === "undefined" || typeof document.addEventListener !== "function") return;
    const onVisibility = () => {
      if (this.disposed || document.visibilityState === "hidden" || !this.sessionToken) return;
      if (Date.now() - this.lastValidatedAtMs >= VISIBILITY_REFRESH_MS) {
        void this.tryRefreshSession();
      }
    };
    this.visibilityListener = onVisibility;
    document.addEventListener("visibilitychange", onVisibility);
  }

  dispose(): void {
    this.disposed = true;
    if (this.proactiveTimer !== null) {
      clearTimeout(this.proactiveTimer);
      this.proactiveTimer = null;
    }
    if (this.visibilityListener && typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", this.visibilityListener);
      this.visibilityListener = null;
    }
  }

  headers(includeJsonContentType = true): Record<string, string> {
    const h: Record<string, string> = {};
    if (includeJsonContentType) {
      h["Content-Type"] = "application/json";
    }
    if (this.sessionToken) {
      h["X-P2A-Token"] = this.sessionToken;
    }
    return h;
  }

  getSseHeaders(): Record<string, string> {
    return this.headers(false);
  }

  async fetchWithTimeout(path: string, init: TransportRequestInit = {}): Promise<Response> {
    const { timeoutMs = CRUD_TIMEOUT_MS, includeJsonContentType = true, headers: extra, signal: extSig, ...rest } = init;
    if (extSig?.aborted) throw cancelError();
    const ctrl = new AbortController();
    let timedOut = false, cancelled = false;
    const timer = timeoutMs > 0 ? setTimeout(() => { if (!cancelled) { timedOut = true; ctrl.abort(); } }, timeoutMs) : null;
    const onAbort = () => { if (!timedOut) { cancelled = true; if (timer !== null) clearTimeout(timer); ctrl.abort(); } };
    extSig?.addEventListener("abort", onAbort, { once: true });
    try {
      const h = extra && !(extra instanceof Headers) && !Array.isArray(extra) ? (extra as Record<string, string>) : {};
      const res = await fetch(`${this.baseUrl}${path}`, { ...rest, headers: { ...this.headers(includeJsonContentType), ...h }, signal: ctrl.signal });
      const rotated = res.headers?.get?.("X-P2A-Session-Rotated")?.trim();
      if (rotated) {
        this.updateSessionToken(rotated);
      } else if (res.ok) {
        this.lastValidatedAtMs = Date.now();
      }
      return res;
    } catch (err) {
      if (timedOut) throw new ApiClientError(408, "REQUEST_TIMEOUT", `Request to ${path} timed out after ${Math.round(timeoutMs / 1000)}s`);
      if (cancelled || extSig?.aborted) throw cancelError();
      throw err;
    } finally {
      if (timer !== null) clearTimeout(timer);
      extSig?.removeEventListener("abort", onAbort);
    }
  }

  private async throwForHttpError(res: Response): Promise<never> {
    const err = (await res.json().catch(() => ({ code: `HTTP_${res.status}`, message: res.statusText || "Request failed" }))) as { code?: string; message?: string };
    throw new ApiClientError(res.status, err.code ?? `HTTP_${res.status}`, err.message ?? res.statusText);
  }

  async parseOrThrow<T>(res: Response): Promise<T> {
    if (!res.ok) await this.throwForHttpError(res);
    return (await res.json()) as T;
  }

  async tryRefreshSession(signal?: AbortSignal): Promise<boolean> {
    if (signal?.aborted) throw cancelError();
    if (!this.refreshInFlight) {
      this.refreshInFlight = (async () => {
        try {
          const res = await this.fetchWithTimeout("/api/v1/session/refresh", {
            method: "POST",
            timeoutMs: CRUD_TIMEOUT_MS
          });
          if (!res.ok) return null;
          const body = (await res.json().catch(() => null)) as { api_token?: string } | null;
          const next = body?.api_token?.trim() || res.headers?.get?.("X-P2A-Session-Rotated")?.trim() || "";
          if (!next) return null;
          this.updateSessionToken(next);
          return next;
        } catch {
          return null;
        } finally {
          this.refreshInFlight = null;
        }
      })();
    }
    const nextToken = await this.refreshInFlight;
    if (signal?.aborted) throw cancelError();
    return Boolean(nextToken);
  }

  private async send<T>(path: string, init: TransportRequestInit | undefined, parse: (r: Response) => Promise<T>): Promise<T> {
    let res = await this.fetchWithTimeout(path, init);
    if (res.status === 401 && path !== "/api/v1/session/refresh") {
      const err = (await res.json().catch(() => ({ code: "HTTP_401", message: res.statusText || "Unauthorized" }))) as { code?: string; message?: string };
      if (err.code === "SECURITY_TOKEN_INVALID") {
        const refreshed = await this.tryRefreshSession(init?.signal);
        if (!refreshed) {
          throw new ApiClientError(401, "SESSION_EXPIRED", "Session expired. Reload page to refresh token.");
        }
        res = await this.fetchWithTimeout(path, init);
      } else {
        throw new ApiClientError(401, err.code ?? "HTTP_401", err.message ?? (res.statusText || "Unauthorized"));
      }
    }
    try {
      return await parse(res);
    } catch (err) {
      if (init?.signal?.aborted && !(err instanceof ApiClientError)) throw cancelError();
      throw err;
    }
  }

  requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
    return this.send(path, init, (r) => this.parseOrThrow<T>(r));
  }

  requestArrayBuffer(path: string, init?: TransportRequestInit): Promise<ArrayBuffer> {
    return this.send(path, init, async (r) => {
      if (!r.ok) await this.throwForHttpError(r);
      return r.arrayBuffer();
    });
  }

  async isServerReady(): Promise<boolean> {
    try {
      const res = await this.fetchWithTimeout("/", {
        cache: "no-store",
        includeJsonContentType: false,
        timeoutMs: 2500
      });
      return res.ok;
    } catch {
      return false;
    }
  }

  fetchIconDataUrl(assetPath: string): Promise<string | null> {
    return this.icons.fetch(assetPath);
  }

  invalidateIcons(): void {
    this.icons.clear();
  }

  subscribeEvents(
    onEvent: (envelope: SseEnvelope) => void,
    options?: SseSubscriptionOptions
  ): () => void {
    return subscribeSseEvents(this, onEvent, options);
  }
}

export function createHttpTransports(baseUrl = "", sessionToken?: string) {
  const http = new HttpTransport(baseUrl, sessionToken);
  return {
    json: http,
    binary: http,
    events: http,
    icons: http
  };
}
