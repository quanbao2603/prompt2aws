/**
 * Shared RAM-only HTTP transport for `prompt2aws-server` `/api/v1` endpoints.
 *
 * Security & Resilience invariants (`AGENTS.md` §7.3, §10, §12, §15):
 * - Reads `X-P2A-Token` strictly from volatile memory (`window.__P2A_BOOTSTRAP__`).
 * - Never writes credentials to browser storage and never puts tokens in query strings.
 * - Enforces `AbortController` request timeouts (15s CRUD default, 30s simulation, 135s discovery, 360s AI).
 * - Deduplicates concurrent icon fetches in-flight with a bounded RAM LRU cache.
 */

import {
  AI_REQUEST_TIMEOUT_MS,
  ApiClientError,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  LONG_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS,
  type TransportPort,
  type TransportRequestInit
} from "./transport";

export {
  AI_REQUEST_TIMEOUT_MS,
  ApiClientError,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  LONG_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS,
  type TransportRequestInit
};

const MAX_ICON_CACHE_ENTRIES = 500;

export class HttpTransport implements TransportPort {
  readonly baseUrl: string;
  private readonly sessionToken: string;
  private readonly iconCache = new Map<string, string>();
  private readonly inFlightIcons = new Map<string, Promise<string | null>>();

  constructor(baseUrl = "", sessionToken?: string) {
    this.baseUrl = baseUrl.replace(/\/$/, "");
    this.sessionToken =
      sessionToken ??
      (typeof window !== "undefined" ? window.__P2A_BOOTSTRAP__?.token ?? "" : "");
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

  async fetchWithTimeout(path: string, init: TransportRequestInit = {}): Promise<Response> {
    const {
      timeoutMs = CRUD_TIMEOUT_MS,
      includeJsonContentType = true,
      headers: extraHeaders,
      signal: externalSignal,
      ...rest
    } = init;

    const controller = new AbortController();
    let timedOut = false;
    let userCancelled = Boolean(externalSignal?.aborted);
    if (userCancelled) {
      throw new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");
    }

    const timer =
      timeoutMs > 0
        ? setTimeout(() => {
            if (!userCancelled) {
              timedOut = true;
              controller.abort();
            }
          }, timeoutMs)
        : null;

    const onExternalAbort = () => {
      if (!timedOut) {
        userCancelled = true;
        if (timer !== null) clearTimeout(timer);
        controller.abort();
      }
    };
    if (externalSignal) {
      externalSignal.addEventListener("abort", onExternalAbort, { once: true });
    }

    try {
      const mergedHeaders: Record<string, string> = {
        ...this.headers(includeJsonContentType),
        ...(extraHeaders && !(extraHeaders instanceof Headers) && !Array.isArray(extraHeaders)
          ? (extraHeaders as Record<string, string>)
          : {})
      };
      return await fetch(`${this.baseUrl}${path}`, {
        ...rest,
        headers: mergedHeaders,
        signal: controller.signal
      });
    } catch (err) {
      if (timedOut) {
        throw new ApiClientError(
          408,
          "REQUEST_TIMEOUT",
          `Request to ${path} timed out after ${Math.round(timeoutMs / 1000)}s`
        );
      }
      if (userCancelled || externalSignal?.aborted) {
        throw new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");
      }
      throw err;
    } finally {
      if (timer !== null) clearTimeout(timer);
      externalSignal?.removeEventListener("abort", onExternalAbort);
    }
  }

  private async throwForHttpError(res: Response): Promise<never> {
    const err = (await res.json().catch(() => ({
      code: `HTTP_${res.status}`,
      message: res.statusText || "Request failed"
    }))) as { code?: string; message?: string };
    throw new ApiClientError(
      res.status,
      err.code ?? `HTTP_${res.status}`,
      err.message ?? res.statusText
    );
  }

  async parseOrThrow<T>(res: Response): Promise<T> {
    if (!res.ok) {
      await this.throwForHttpError(res);
    }
    return (await res.json()) as T;
  }

  async requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
    const res = await this.fetchWithTimeout(path, init);
    try {
      return await this.parseOrThrow<T>(res);
    } catch (err) {
      if (init?.signal?.aborted && !(err instanceof ApiClientError)) {
        throw new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");
      }
      throw err;
    }
  }

  async requestArrayBuffer(path: string, init?: TransportRequestInit): Promise<ArrayBuffer> {
    const res = await this.fetchWithTimeout(path, init);
    try {
      if (!res.ok) {
        await this.throwForHttpError(res);
      }
      return await res.arrayBuffer();
    } catch (err) {
      if (init?.signal?.aborted && !(err instanceof ApiClientError)) {
        throw new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");
      }
      throw err;
    }
  }

  async fetchIconDataUrl(assetPath: string): Promise<string | null> {
    const cleaned = assetPath.replace(/^\/+/, "");
    if (!cleaned) return null;

    const cached = this.iconCache.get(cleaned);
    if (cached) {
      // Refresh LRU ordering.
      this.iconCache.delete(cleaned);
      this.iconCache.set(cleaned, cached);
      return cached;
    }

    const existing = this.inFlightIcons.get(cleaned);
    if (existing) return existing;

    const promise = (async (): Promise<string | null> => {
      try {
        const encoded = cleaned
          .split("/")
          .map((seg) => encodeURIComponent(seg))
          .join("/");
        const res = await this.fetchWithTimeout(`/api/v1/catalog/icons/${encoded}`, {
          includeJsonContentType: false,
          timeoutMs: CRUD_TIMEOUT_MS
        });
        if (!res.ok) return null;
        const svgText = await res.text();
        if (!svgText.includes("<svg")) return null;
        const dataUrl = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svgText)}`;
        if (this.iconCache.size >= MAX_ICON_CACHE_ENTRIES) {
          const oldestKey = this.iconCache.keys().next().value;
          if (oldestKey !== undefined) {
            this.iconCache.delete(oldestKey);
          }
        }
        this.iconCache.set(cleaned, dataUrl);
        return dataUrl;
      } catch {
        return null;
      } finally {
        this.inFlightIcons.delete(cleaned);
      }
    })();

    this.inFlightIcons.set(cleaned, promise);
    return promise;
  }

  invalidateIcons(): void {
    this.iconCache.clear();
    this.inFlightIcons.clear();
  }
}
