/**
 * Tauri v2 in-process IPC transport (`window.__TAURI_INTERNALS__.invoke`).
 * Loaded lazily ONLY when `isTauriRuntime()` is true so Web builds keep `app-core` minimal.
 */

import {
  buildAiProposeArgs,
  dispatchTauriDocumentRoute,
  unsupportedDesktopRoute
} from "./tauriRouteHandlers";
import {
  ApiClientError,
  createIconCache,
  isTauriRuntime,
  type SseSubscriptionOptions,
  type TransportPort,
  type TransportRequestInit
} from "./transport";
import type { SseEnvelope } from "./types";

export { isTauriRuntime };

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
  if (
    code.includes("CONFLICT") ||
    code === "PROPOSAL_ALREADY_COMMITTED" ||
    code === "LOCK_BUSY" ||
    code === "PERSISTENCE_LOCK_BUSY"
  ) {
    return 409;
  }
  if (code === "APP_APPROVAL_REQUIRED") return 428;
  if (/^(?:SECURITY_|DESKTOP_PATH_TRAVERSAL$|POLICY_DENIED$)/.test(code)) return 403;
  if (/^(?:APP_VALIDATION_BLOCKED$|APP_DOCUMENT_LIMIT_EXCEEDED$|VALIDATION_|SCHEMA_|IAC_|INVALID_IMAGE$)/.test(code)) {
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
  const s = typeof res === "string" ? res : res && typeof res === "object" ? ((res as { data_url?: string; svg?: string }).data_url ?? (res as { svg?: string }).svg) : null;
  if (typeof s !== "string") return null;
  if (s.startsWith("data:")) return s;
  return s.includes("<svg") ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(s)}` : null;
}

const TAURI_EVENT_POLL_INTERVAL_MS = 4_000;

export class TauriTransport implements TransportPort {
  private readonly icons = createIconCache(async (cleaned) =>
    toSvgDataUrl(await this.invokeCmd<unknown>("cmd_get_catalog_icon", { assetPath: cleaned }))
  );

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

    const routes: Record<string, () => Promise<T>> = {
      "GET /api/v1/health": () => inv("cmd_health"),
      "GET /api/v1/documents": () => inv("cmd_list_documents"),
      "POST /api/v1/documents": () => inv("cmd_save_document", { expectedRevision: body.expected_document_revision ?? null, document: body.document, summary: (body.summary as string | undefined) ?? "Saved from desktop canvas", approveDestructive: Boolean(body.approve_destructive), approvalToken: body.approval_token ?? null }),
      "POST /api/v1/documents/replace-preview": () => inv("cmd_preview_replace_document", { expectedDocumentRevision: body.expected_document_revision ?? null, document: body.document, issueApprovalToken: Boolean(body.issue_approval_token) }),
      "POST /api/v1/documents/from-sample": () => inv("cmd_create_from_sample", { sampleId: body.sample_id, documentId: body.document_id ?? null, title: body.title ?? null }),
      "POST /api/v1/documents/import-yaml": () => inv("cmd_import_yaml", { content: body.content, format: body.format ?? "yaml", save: body.save ?? true, documentIdOverride: body.document_id_override ?? null }),
      "POST /api/v1/documents/generate": () => inv("cmd_ai_propose", buildAiProposeArgs((body.document_id as string) ?? null, true, body)),
      "POST /api/v1/import/drawio": () => inv("cmd_import_drawio", { xml: body.xml, documentId: body.document_id ?? null, pageName: body.page_name ?? null }),
      "POST /api/v1/import/iac-preview": () => inv("cmd_import_iac_preview", { sourceKind: body.source_kind, sourceId: body.source_id ?? null, content: body.content }),
      "GET /api/v1/catalog/search": () => inv("cmd_search_catalog", { query: sp.get("q") ?? "", limit: Number(sp.get("limit") ?? 30) }),
      "GET /api/v1/catalog/metadata": () => inv("cmd_get_catalog_metadata"),
      "POST /api/v1/catalog/sync": async () => { const res = await inv<T>("cmd_sync_catalog"); this.invalidateIcons(); return res; },
      "GET /api/v1/session/byok": () => inv("cmd_get_byok_status"),
      "POST /api/v1/session/byok": () => inv("cmd_set_byok_session", { provider: body.provider, apiKey: body.api_key ?? null, baseUrl: typeof body.base_url === "string" ? body.base_url : null, clearBaseUrl: body.base_url === null }),
      "POST /api/v1/session/byok/test": () => unsupportedDesktopRoute("Session BYOK connectivity probing"),
      "GET /api/v1/session/models": () => inv("cmd_list_session_models"),
      "POST /api/v1/session/models": () => inv("cmd_save_session_model", { request: { id: body.id ?? null, provider_preset: body.provider_preset, protocol: body.protocol, model_id: body.model_id, api_key: body.api_key ?? null, clear_api_key: body.clear_api_key ?? null, base_url: body.base_url ?? null } }),
      "POST /api/v1/session/models/test": () => unsupportedDesktopRoute("Session model connectivity probing"),
      "GET /api/v1/discovery/targets": () => unsupportedDesktopRoute("Cloud discovery target listing"),
      "POST /api/v1/discovery/preview": () => unsupportedDesktopRoute("Cloud discovery preview"),
      "GET /api/v1/workspace/iac-files": () => inv("cmd_list_workspace_iac_files"),
      "GET /api/v1/mcp-proposals": () => inv("cmd_list_workspace_mcp_proposals", { documentId: sp.get("document_id") ?? null })
    };
    const exact = routes[`${method} ${pathname}`];
    if (exact) return exact();
    const byokDel = method === "DELETE" ? pathname.match(/^\/api\/v1\/session\/byok\/([^/]+)$/) : null;
    if (byokDel) return inv("cmd_delete_byok_session", { provider: decodeURIComponent(byokDel[1]) });
    const modelDel = method === "DELETE" ? pathname.match(/^\/api\/v1\/session\/models\/([^/]+)$/) : null;
    if (modelDel) return inv("cmd_delete_session_model", { id: decodeURIComponent(modelDel[1]) });
    const wsPreview = method === "GET" ? pathname.match(/^\/api\/v1\/mcp-proposals\/([^/]+)\/preview$/) : null;
    if (wsPreview) return inv("cmd_preview_workspace_mcp_proposal", { proposalId: decodeURIComponent(wsPreview[1]) });
    const wsDecide = method === "POST" ? pathname.match(/^\/api\/v1\/mcp-proposals\/([^/]+)\/decide$/) : null;
    if (wsDecide) {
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
      unsupportedDesktopRoute("ZIP bundle export");
    }
    unsupportedDesktopRoute(`Binary IPC route (${method} ${pathname})`);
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
    let active = true;
    let inFlight = false;
    let lastProposalSig = "";
    options?.onStatusChange?.(true);

    const poll = async () => {
      if (!active || inFlight) return;
      inFlight = true;
      try {
        const res = await this.requestJson<{
          proposals?: Array<{ proposal_id?: string; status?: string; state_revision?: number }>;
        }>("/api/v1/mcp-proposals");
        if (!active) return;
        const list = Array.isArray(res?.proposals) ? res.proposals : [];
        const sig = list
          .map((p) => `${p.proposal_id ?? ""}:${p.status ?? ""}:${p.state_revision ?? 0}`)
          .join("|");
        if (sig !== lastProposalSig) {
          lastProposalSig = sig;
          onEvent({
            schema_version: 1,
            event: "mcp_proposals_changed",
            data: { pending_count: list.length }
          });
        }
      } catch {
        // Bounded background poll: swallow transient IPC errors without crashing.
      } finally {
        inFlight = false;
      }
    };

    const timer = setInterval(() => {
      void poll();
    }, TAURI_EVENT_POLL_INTERVAL_MS);

    return () => {
      active = false;
      clearInterval(timer);
      options?.onStatusChange?.(false);
    };
  }
}
