/**
 * Tauri v2 in-process IPC transport (`window.__TAURI_INTERNALS__.invoke`).
 * Loaded lazily ONLY when `isTauriRuntime()` is true so Web builds keep `app-core` minimal.
 */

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

function buildAiProposeArgs(documentId: string | null, isGenerate: boolean, body: Record<string, unknown>) {
  return {
    request: {
      document_id: documentId,
      document_title: body.document_title ?? null,
      is_generate: isGenerate,
      page_id: body.page_id ?? null,
      prompt: body.prompt ?? "",
      provider: body.provider ?? "mock",
      model: body.model ?? null,
      model_profile_id: body.model_profile_id ?? null,
      selection: body.selection ?? {},
      max_heal_rounds: body.max_heal_rounds ?? null,
      request_id: body.request_id ?? null,
      image: body.image ?? null
    }
  };
}

export class TauriTransport implements TransportPort {
  private readonly iconCache = new Map<string, string>();
  private readonly inFlightIcons = new Map<string, Promise<string | null>>();

  private async invokeCmd<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    const invoke = getTauriInvoke();
    return unwrapIpcResponse<T>(await invoke<unknown>(cmd, args));
  }

  async requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
    const method = (init?.method ?? "GET").toUpperCase();
    const url = new URL(path, "http://tauri.localhost");
    const { pathname, searchParams: sp } = url;
    const body = parseJsonBody(init);

    if (method === "GET" && pathname === "/api/v1/health") {
      return this.invokeCmd<T>("cmd_health");
    }
    if (pathname === "/api/v1/documents") {
      if (method === "GET") return this.invokeCmd<T>("cmd_list_documents");
      if (method === "POST") {
        return this.invokeCmd<T>("cmd_save_document", {
          expectedRevision: body.expected_document_revision ?? null,
          document: body.document,
          summary: (body.summary as string | undefined) ?? "Saved from desktop canvas"
        });
      }
    }
    if (method === "POST" && pathname === "/api/v1/documents/from-sample") {
      return this.invokeCmd<T>("cmd_create_from_sample", {
        sampleId: body.sample_id,
        documentId: body.document_id ?? null,
        title: body.title ?? null
      });
    }
    if (method === "POST" && pathname === "/api/v1/documents/import-yaml") {
      return this.invokeCmd<T>("cmd_import_yaml", {
        content: body.content,
        format: body.format ?? "yaml",
        save: body.save ?? true,
        documentIdOverride: body.document_id_override ?? null
      });
    }
    if (method === "POST" && pathname === "/api/v1/documents/generate") {
      return this.invokeCmd<T>("cmd_ai_propose", buildAiProposeArgs((body.document_id as string) ?? null, true, body));
    }
    if (method === "POST" && pathname === "/api/v1/import/drawio") {
      return this.invokeCmd<T>("cmd_import_drawio", {
        xml: body.xml,
        documentId: body.document_id ?? null,
        pageName: body.page_name ?? null
      });
    }
    if (method === "GET" && pathname === "/api/v1/catalog/search") {
      return this.invokeCmd<T>("cmd_search_catalog", {
        query: sp.get("q") ?? "",
        limit: Number(sp.get("limit") ?? 30)
      });
    }
    if (method === "GET" && pathname === "/api/v1/catalog/metadata") {
      return this.invokeCmd<T>("cmd_get_catalog_metadata");
    }
    if (method === "POST" && pathname === "/api/v1/catalog/sync") {
      const res = await this.invokeCmd<T>("cmd_sync_catalog");
      this.invalidateIcons();
      return res;
    }
    if (pathname === "/api/v1/session/models") {
      if (method === "GET") return this.invokeCmd<T>("cmd_list_session_models");
      if (method === "POST") {
        return this.invokeCmd<T>("cmd_save_session_model", {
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
      throw new ApiClientError(
        501,
        "DESKTOP_IPC_UNSUPPORTED",
        "Session model connectivity probing is not available in offline desktop IPC mode"
      );
    }
    const modelDeleteMatch = pathname.match(/^\/api\/v1\/session\/models\/([^/]+)$/);
    if (method === "DELETE" && modelDeleteMatch) {
      return this.invokeCmd<T>("cmd_delete_session_model", { id: decodeURIComponent(modelDeleteMatch[1]) });
    }
    if (method === "POST" && pathname === "/api/v1/discovery/preview") {
      throw new ApiClientError(
        501,
        "DESKTOP_IPC_UNSUPPORTED",
        "Cloud discovery preview is not available in offline desktop IPC mode"
      );
    }

    const docMatch = pathname.match(/^\/api\/v1\/documents\/([^/]+)(\/.*)?$/);
    if (docMatch) {
      return this.dispatchDocumentRoute<T>(method, decodeURIComponent(docMatch[1]), docMatch[2] ?? "", sp, body);
    }
    throw new ApiClientError(404, "TAURI_UNSUPPORTED_ROUTE", `Unsupported desktop IPC route: ${method} ${pathname}`);
  }

  private async dispatchDocumentRoute<T>(
    method: string,
    documentId: string,
    sub: string,
    sp: URLSearchParams,
    body: Record<string, unknown>
  ): Promise<T> {
    const key = `${method} ${sub}`;
    switch (key) {
      case "GET ":
        return this.invokeCmd<T>("cmd_get_document", { documentId });
      case "POST /reset-sample":
        return this.invokeCmd<T>("cmd_reset_sample", { documentId });
      case "POST /save-copy":
        return this.invokeCmd<T>("cmd_save_copy", { documentId });
      case "GET /layout": {
        const layoutData = await this.invokeCmd<Record<string, unknown>>("cmd_layout_document", { documentId });
        if (layoutData.document) return layoutData as T;
        const docData = await this.invokeCmd<{ document?: unknown }>("cmd_get_document", { documentId });
        return {
          api_version: "v1",
          topology_fingerprint: "",
          full_fingerprint: "",
          ...layoutData,
          document: docData.document ?? docData
        } as T;
      }
      case "POST /layout-patch":
        return this.invokeCmd<T>("cmd_apply_layout_patch", {
          documentId,
          expectedRevision: body.expected_document_revision,
          patch: body.patch
        });
      case "POST /topology-patch":
        return this.invokeCmd<T>("cmd_apply_topology_patch", {
          documentId,
          expectedRevision: body.expected_document_revision,
          patch: body.patch,
          approveDestructive: Boolean(body.approve_destructive)
        });
      case "POST /commands/add-element":
        return this.invokeCmd<T>("cmd_add_element_atomic", { documentId, request: body });
      case "POST /commands/auto-layout":
        return this.invokeCmd<T>("cmd_auto_layout_atomic", { documentId, request: body });
      case "GET /versions":
        return this.invokeCmd<T>("cmd_list_versions", { documentId });
      case "POST /export":
        return this.invokeCmd<T>("cmd_export_artifact", {
          documentId,
          format: body.format,
          theme: body.theme ?? "aws_official",
          scale: body.scale ?? 1.0,
          strictAws: Boolean(body.strict_aws),
          pageId: body.page_id ?? null
        });
      case "GET /workbench/terraform":
        return this.invokeCmd<T>("cmd_generate_terraform", {
          documentId,
          format: sp.get("format") ?? "terraform",
          pageId: sp.get("page_id") ?? null
        });
      case "GET /workbench/pricing": {
        const data = await this.invokeCmd<Record<string, unknown>>("cmd_estimate_pricing", { documentId });
        return ("pricing" in data ? data : { pricing: data }) as T;
      }
      case "POST /workbench/simulate": {
        const data = await this.invokeCmd<Record<string, unknown>>("cmd_simulate", {
          documentId,
          seed: body.seed ?? 42
        });
        return { simulation: data.simulation ?? data.run, provenance: data.provenance } as T;
      }
      case "GET /review": {
        const raw = sp.get("budget");
        const budget = raw !== null && raw !== "" ? Number(raw) : null;
        return this.invokeCmd<T>("cmd_review_document", {
          documentId,
          budget: Number.isFinite(budget) ? budget : null,
          strict: sp.get("strict") === "true",
          includeNotApplicable: sp.get("include_not_applicable") === "true"
        });
      }
      case "POST /review/autofix-preview":
        return this.invokeCmd<T>("cmd_preview_autofix", {
          documentId,
          findingId: body.finding_id,
          monthlyBudgetUsd: body.monthly_budget_usd ?? null,
          pageId: body.page_id ?? null
        });
      case "POST /iac/validate":
        return this.invokeCmd<T>("cmd_validate_iac", {
          documentId,
          files: body.files ?? null,
          pageId: body.page_id ?? null
        });
      case "POST /drift/compare":
        return this.invokeCmd<T>("cmd_compare_drift", {
          documentId,
          sourceKind: body.source_kind,
          sourceId: body.source_id ?? null,
          content: body.content,
          policy: body.policy ?? null
        });
      case "GET /ai/messages": {
        const raw = sp.get("limit");
        const limit = raw ? Number(raw) : 100;
        const data = await this.invokeCmd<unknown>("cmd_list_chat_messages", {
          documentId,
          limit: Number.isFinite(limit) ? limit : 100
        });
        return (Array.isArray(data) ? { document_id: documentId, messages: data } : data) as T;
      }
      case "DELETE /ai/messages":
        return this.invokeCmd<T>("cmd_clear_chat_messages", { documentId });
      case "POST /ai/propose":
        return this.invokeCmd<T>("cmd_ai_propose", buildAiProposeArgs(documentId, false, body));
      case "POST /ai/commit":
        return this.invokeCmd<T>("cmd_ai_commit", {
          documentId,
          proposalId: body.proposal_id,
          expectedDocumentRevision: body.expected_document_revision,
          expectedTopologyFingerprint: body.expected_topology_fingerprint,
          approved: Boolean(body.approved)
        });
      default: {
        const restoreMatch = sub.match(/^\/versions\/([^/]+)\/restore$/);
        if (method === "POST" && restoreMatch) {
          return this.invokeCmd<T>("cmd_restore_version", {
            documentId,
            versionId: decodeURIComponent(restoreMatch[1]),
            expectedRevision: body.expected_document_revision,
            approved: Boolean(body.approved)
          });
        }
        throw new ApiClientError(
          404,
          "TAURI_UNSUPPORTED_ROUTE",
          `Unsupported desktop IPC document route: ${method} /api/v1/documents/${documentId}${sub}`
        );
      }
    }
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
