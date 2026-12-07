/**
 * Tauri v2 in-process IPC transport (`window.__TAURI_INTERNALS__.invoke`).
 * Loaded lazily ONLY when `isTauriRuntime()` is true so Web builds keep `app-core` minimal.
 */

import { buildAiProposeArgs, dispatchTauriDocumentRoute } from "./tauriRouteHandlers";
import {
  ApiClientError,
  isTauriRuntime,
  type SseSubscriptionOptions,
  type TransportPort,
  type TransportRequestInit
} from "./transport";
import type { SseEnvelope } from "./types";

export { isTauriRuntime };

const MAX_ICON_CACHE_ENTRIES = 500;

interface TauriInternals {
  invoke: <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
}

interface DesktopIpcEnvelope {
  ipc_version: string;
  ok: boolean;
  network_state?: string;
  data?: unknown;
  error_code?: string | null;
  error_message?: string | null;
}

function getTauriInvoke(): TauriInternals["invoke"] {
  const invoke =
    typeof window !== "undefined"
      ? (window as { __TAURI_INTERNALS__?: Partial<TauriInternals> }).__TAURI_INTERNALS__?.invoke
      : undefined;
  if (typeof invoke !== "function") {
    throw new ApiClientError(503, "TAURI_UNAVAILABLE", "Tauri IPC bridge is unavailable");
  }
  return invoke;
}

function mapErrorCodeToStatus(code?: string | null): number {
  if (!code) return 400;
  if (code.endsWith("_NOT_FOUND") || code === "NOT_FOUND") return 404;
  if (code.includes("CONFLICT") || code === "PROPOSAL_ALREADY_COMMITTED") return 409;
  if (code === "APP_APPROVAL_REQUIRED") return 428;
  if (code.startsWith("SECURITY_") || code === "DESKTOP_PATH_TRAVERSAL" || code === "POLICY_DENIED") {
    return 403;
  }
  if (code.startsWith("VALIDATION_") || code.startsWith("SCHEMA_") || code.startsWith("IAC_") || code === "INVALID_IMAGE") {
    return 422;
  }
  return 400;
}

function unwrapIpcResponse<T>(raw: unknown): T {
  if (raw && typeof raw === "object" && "ok" in raw && "ipc_version" in raw) {
    const env = raw as DesktopIpcEnvelope;
    if (!env.ok) {
      throw new ApiClientError(
        mapErrorCodeToStatus(env.error_code),
        env.error_code ?? "DESKTOP_IPC_ERROR",
        env.error_message ?? "Desktop IPC command failed"
      );
    }
    return env.data as T;
  }
  return raw as T;
}

function parseJsonBody(init?: TransportRequestInit): Record<string, unknown> {
  if (!init?.body || typeof init.body !== "string") return {};
  try {
    return JSON.parse(init.body) as Record<string, unknown>;
  } catch {
    return {};
  }
}

function toSvgDataUrl(res: unknown): string | null {
  if (typeof res === "string") {
    if (res.startsWith("data:")) return res;
    return res.includes("<svg") ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(res)}` : null;
  }
  if (!res || typeof res !== "object") return null;
  const obj = res as { svg?: unknown; data_url?: unknown };
  if (typeof obj.data_url === "string" && obj.data_url.startsWith("data:")) return obj.data_url;
  if (typeof obj.svg === "string" && obj.svg.includes("<svg")) {
    return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(obj.svg)}`;
  }
  return null;
}

function unsupported(feature: string): never {
  throw new ApiClientError(
    501,
    "DESKTOP_IPC_UNSUPPORTED",
    `${feature} is not available in offline desktop IPC mode`
  );
}

export class TauriTransport implements TransportPort {
  private readonly iconCache = new Map<string, string>();
  private readonly inFlightIcons = new Map<string, Promise<string | null>>();

  private async invokeCmd<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    const invoke = getTauriInvoke();
    return unwrapIpcResponse<T>(await invoke<unknown>(cmd, args));
  }

  async requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
    const inv = <R = T>(cmd: string, args?: Record<string, unknown>) => this.invokeCmd<R>(cmd, args);
    const method = (init?.method ?? "GET").toUpperCase();
    const url = new URL(path, "http://tauri.localhost");
    const { pathname, searchParams: sp } = url;
    const body = parseJsonBody(init);

    if (method === "GET" && pathname === "/api/v1/health") return inv("cmd_health");
    if (pathname === "/api/v1/documents") {
      if (method === "GET") return inv("cmd_list_documents");
      if (method === "POST") {
        return inv("cmd_save_document", {
          expectedRevision: body.expected_document_revision ?? null,
          document: body.document,
          summary: (body.summary as string | undefined) ?? "Saved from desktop canvas"
        });
      }
    }
    if (method === "POST" && pathname === "/api/v1/documents/from-sample") {
      return inv("cmd_create_from_sample", {
        sampleId: body.sample_id,
        documentId: body.document_id ?? null,
        title: body.title ?? null
      });
    }
    if (method === "POST" && pathname === "/api/v1/documents/import-yaml") {
      return inv("cmd_import_yaml", {
        content: body.content,
        format: body.format ?? "yaml",
        save: body.save ?? true,
        documentIdOverride: body.document_id_override ?? null
      });
    }
    if (method === "POST" && pathname === "/api/v1/documents/generate") {
      return inv("cmd_ai_propose", buildAiProposeArgs((body.document_id as string) ?? null, true, body));
    }
    if (method === "POST" && pathname === "/api/v1/import/drawio") {
      return inv("cmd_import_drawio", {
        xml: body.xml,
        documentId: body.document_id ?? null,
        pageName: body.page_name ?? null
      });
    }
    if (method === "POST" && pathname === "/api/v1/import/iac-preview") {
      return inv("cmd_import_iac_preview", {
        sourceKind: body.source_kind,
        sourceId: body.source_id ?? null,
        content: body.content
      });
    }
    if (method === "GET" && pathname === "/api/v1/catalog/search") {
      return inv("cmd_search_catalog", {
        query: sp.get("q") ?? "",
        limit: Number(sp.get("limit") ?? 30)
      });
    }
    if (method === "GET" && pathname === "/api/v1/catalog/metadata") return inv("cmd_get_catalog_metadata");
    if (method === "POST" && pathname === "/api/v1/catalog/sync") {
      const res = await inv("cmd_sync_catalog");
      this.invalidateIcons();
      return res;
    }
    if (pathname === "/api/v1/session/models") {
      if (method === "GET") return inv("cmd_list_session_models");
      if (method === "POST") {
        return inv("cmd_save_session_model", {
          request: {
            id: body.id ?? null,
            provider_preset: body.provider_preset,
            protocol: body.protocol,
            model_id: body.model_id,
            api_key: body.api_key ?? null,
            base_url: body.base_url ?? null
          }
        });
      }
    }
    if (method === "POST" && pathname === "/api/v1/session/models/test") {
      unsupported("Session model connectivity probing");
    }
    const modelDeleteMatch = pathname.match(/^\/api\/v1\/session\/models\/([^/]+)$/);
    if (method === "DELETE" && modelDeleteMatch) {
      return inv("cmd_delete_session_model", { id: decodeURIComponent(modelDeleteMatch[1]) });
    }
    if (method === "POST" && pathname === "/api/v1/discovery/preview") {
      unsupported("Cloud discovery preview");
    }
    if (method === "GET" && pathname === "/api/v1/mcp-proposals") {
      return inv("cmd_list_workspace_mcp_proposals", { documentId: sp.get("document_id") ?? null });
    }
    const wsPreview = pathname.match(/^\/api\/v1\/mcp-proposals\/([^/]+)\/preview$/);
    if (method === "GET" && wsPreview) {
      return inv("cmd_preview_workspace_mcp_proposal", { proposalId: decodeURIComponent(wsPreview[1]) });
    }
    const wsDecide = pathname.match(/^\/api\/v1\/mcp-proposals\/([^/]+)\/decide$/);
    if (method === "POST" && wsDecide) {
      return inv("cmd_decide_workspace_mcp_proposal", {
        proposalId: decodeURIComponent(wsDecide[1]),
        decision: body.decision,
        expectedDocumentRevision: body.expected_document_revision ?? null,
        expectedStateRevision: body.expected_state_revision ?? null,
        approvalToken: body.approval_token ?? null
      });
    }

    const docMatch = pathname.match(/^\/api\/v1\/documents\/([^/]+)(\/.*)?$/);
    if (docMatch) {
      return dispatchTauriDocumentRoute<T>(
        inv,
        method,
        decodeURIComponent(docMatch[1]),
        docMatch[2] ?? "",
        sp,
        body
      );
    }
    throw new ApiClientError(404, "TAURI_UNSUPPORTED_ROUTE", `Unsupported desktop IPC route: ${method} ${pathname}`);
  }

  async requestArrayBuffer(path: string, init?: TransportRequestInit): Promise<ArrayBuffer> {
    const method = (init?.method ?? "GET").toUpperCase();
    const { pathname } = new URL(path, "http://tauri.localhost");
    if (method === "POST" && /^\/api\/v1\/documents\/[^/]+\/export-bundle$/.test(pathname)) {
      unsupported("ZIP bundle export");
    }
    unsupported(`Binary IPC route (${method} ${pathname})`);
  }

  async fetchIconDataUrl(assetPath: string): Promise<string | null> {
    const cleaned = assetPath.replace(/^\/+/, "");
    if (!cleaned) return null;

    const cached = this.iconCache.get(cleaned);
    if (cached) {
      this.iconCache.delete(cleaned);
      this.iconCache.set(cleaned, cached);
      return cached;
    }

    const existing = this.inFlightIcons.get(cleaned);
    if (existing) return existing;

    const promise = (async (): Promise<string | null> => {
      try {
        const res = await this.invokeCmd<unknown>("cmd_get_catalog_icon", { assetPath: cleaned });
        const dataUrl = toSvgDataUrl(res);
        if (!dataUrl) return null;
        if (this.iconCache.size >= MAX_ICON_CACHE_ENTRIES) {
          const oldest = this.iconCache.keys().next().value;
          if (oldest !== undefined) this.iconCache.delete(oldest);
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

  subscribeEvents(
    _onEvent: (envelope: SseEnvelope) => void,
    _options?: SseSubscriptionOptions
  ): () => void {
    return () => undefined;
  }
}
