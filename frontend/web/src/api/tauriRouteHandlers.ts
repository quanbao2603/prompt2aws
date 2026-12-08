/**
 * Document-scoped route dispatch table for `TauriTransport`.
 * Kept separate from `tauriTransport.ts` to respect Gate 9 LOC limits.
 */

import { ApiClientError } from "./transport";

export type TauriInvokeFn = <R>(cmd: string, args?: Record<string, unknown>) => Promise<R>;

export function unsupportedDesktopRoute(feature: string): never {
  throw new ApiClientError(501, "DESKTOP_IPC_UNSUPPORTED", `${feature} is unavailable in desktop IPC mode`);
}

export function buildAiProposeArgs(
  documentId: string | null,
  isGenerate: boolean,
  body: Record<string, unknown>
) {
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

export async function dispatchTauriDocumentRoute<T>(
  inv: TauriInvokeFn,
  method: string,
  documentId: string,
  sub: string,
  sp: URLSearchParams,
  body: Record<string, unknown>
): Promise<T> {
  const key = `${method} ${sub}`;
  const simple: Record<string, () => Promise<unknown>> = {
    "GET ": () => inv("cmd_get_document", { documentId }),
    "DELETE ": () => {
      const r = body.expected_document_revision ?? sp.get("expected_document_revision");
      return inv("cmd_delete_document", { documentId, expectedDocumentRevision: r != null ? Number(r) : undefined, approvalToken: body.approval_token ?? null });
    },
    "POST /replace-commit": () => inv("cmd_commit_replace_document", { documentId, expectedDocumentRevision: body.expected_document_revision ?? null, document: body.document, summary: (body.summary as string | undefined) ?? "Replaced from desktop canvas", approveDestructive: Boolean(body.approve_destructive), approvalToken: body.approval_token ?? null }),
    "POST /delete-approval": () => inv("cmd_request_delete_approval", { documentId, expectedDocumentRevision: body.expected_document_revision }),
    "POST /reset-sample": () => inv("cmd_reset_sample", { documentId }),
    "POST /save-copy": () => inv("cmd_save_copy", { documentId, title: body?.title ?? null }),
    "POST /pages": () => inv("cmd_add_page", { documentId, expectedDocumentRevision: body.expected_document_revision, name: body.name, direction: body.direction ?? null }),
    "GET /layout": async () => {
      const pageId = sp.get("page_id") ?? null;
      const ld = await inv<Record<string, unknown>>("cmd_layout_document", { documentId, pageId });
      if (ld.document) return ld;
      const dd = await inv<{ document?: unknown }>("cmd_get_document", { documentId });
      return { api_version: "v1", topology_fingerprint: "", full_fingerprint: "", ...ld, document: dd.document ?? dd };
    },
    "POST /layout-patch": () => inv("cmd_apply_layout_patch", { documentId, expectedRevision: body.expected_document_revision, patch: body.patch }),
    "POST /topology-patch": () => inv("cmd_apply_topology_patch", { documentId, expectedRevision: body.expected_document_revision, patch: body.patch, approveDestructive: Boolean(body.approve_destructive) }),
    "POST /commands/add-element": () => inv("cmd_add_element_atomic", { documentId, request: body }),
    "POST /commands/move-node-parent": () => inv("cmd_move_node_parent_atomic", { documentId, request: body }),
    "POST /commands/auto-layout": () => inv("cmd_auto_layout_atomic", { documentId, request: body }),
    "POST /commands/duplicate": () => inv("cmd_duplicate_elements_atomic", { documentId, request: body }),
    "GET /versions": () => inv("cmd_list_versions", { documentId }),
    "POST /undo": () => inv("cmd_undo_document", { documentId, expectedDocumentRevision: body.expected_document_revision, approvalToken: body.approval_token ?? null }),
    "POST /redo": () => inv("cmd_redo_document", { documentId, expectedDocumentRevision: body.expected_document_revision, approvalToken: body.approval_token ?? null }),
    "POST /export": () => inv("cmd_export_artifact", { documentId, format: body.format, theme: body.theme ?? "aws_official", scale: body.scale ?? 1, strictAws: Boolean(body.strict_aws), pageId: body.page_id ?? null }),
    "GET /workbench/terraform": () => inv("cmd_generate_terraform", { documentId, format: sp.get("format") ?? "terraform", pageId: sp.get("page_id") ?? null }),
    "GET /workbench/pricing": async () => { const d = await inv<Record<string, unknown>>("cmd_estimate_pricing", { documentId }); return "pricing" in d ? d : { pricing: d }; },
    "POST /workbench/pricing": () => unsupportedDesktopRoute("Pricing what-if estimation"),
    "POST /workbench/simulate": async () => { const d = await inv<Record<string, unknown>>("cmd_simulate", { documentId, pageId: body.page_id ?? null, seed: body.seed ?? 42, initialRequests: body.initial_requests ?? null, maxEvents: body.max_events ?? null }); return { simulation: d.simulation ?? d.run, provenance: d.provenance }; },
    "GET /review": () => { const raw = sp.get("budget"), b = raw !== null && raw !== "" ? Number(raw) : null; return inv("cmd_review_document", { documentId, budget: Number.isFinite(b) ? b : null, strict: sp.get("strict") === "true", includeNotApplicable: sp.get("include_not_applicable") === "true" }); },
    "POST /review/autofix-preview": () => inv("cmd_preview_autofix", { documentId, findingId: body.finding_id, monthlyBudgetUsd: body.monthly_budget_usd ?? null, pageId: body.page_id ?? null }),
    "POST /iac/validate": () => inv("cmd_validate_iac", { documentId, files: body.files ?? null, pageId: body.page_id ?? null }),
    "POST /drift/compare": () => inv("cmd_compare_drift", { documentId, sourceKind: body.source_kind, sourceId: body.source_id ?? null, content: body.content, policy: body.policy ?? null }),
    "POST /drift/compare-path": () => inv("cmd_compare_drift_path", { documentId, relPath: body.rel_path ?? body.relative_path, sourceKind: body.source_kind ?? null, policy: body.policy ?? null }),
    "POST /drift/sync-apply": () => inv("cmd_apply_drift_sync", { documentId, request: body }),
    "GET /ai/messages": async () => { const raw = sp.get("limit"), l = raw ? Number(raw) : 100, d = await inv<unknown>("cmd_list_chat_messages", { documentId, limit: Number.isFinite(l) ? l : 100 }); return Array.isArray(d) ? { document_id: documentId, messages: d } : d; },
    "DELETE /ai/messages": () => inv("cmd_clear_chat_messages", { documentId }),
    "POST /ai/propose": () => inv("cmd_ai_propose", buildAiProposeArgs(documentId, false, body)),
    "POST /ai/ask": () => unsupportedDesktopRoute("AI architecture Q&A"),
    "POST /ai/commit": () => inv("cmd_ai_commit", { documentId, proposalId: body.proposal_id, expectedDocumentRevision: body.expected_document_revision, expectedTopologyFingerprint: body.expected_topology_fingerprint, approved: Boolean(body.approved) }),
    "GET /mcp-proposals": () => inv("cmd_list_mcp_proposals", { documentId })
  };
  if (simple[key]) return simple[key]() as Promise<T>;
  const mPage = sub.match(/^\/pages\/([^/]+)$/);
  if (mPage && method === "PATCH") {
    return inv("cmd_rename_page", { documentId, pageId: decodeURIComponent(mPage[1]), expectedDocumentRevision: body.expected_document_revision, name: body.name });
  }
  if (mPage && method === "DELETE") {
    return inv("cmd_delete_page", {
      documentId,
      pageId: decodeURIComponent(mPage[1]),
      expectedDocumentRevision: body.expected_document_revision,
      approveDestructive: Boolean(body.approve_destructive ?? body.approved),
      approved: Boolean(body.approved ?? body.approve_destructive),
      approvalToken: body.approval_token ?? null
    });
  }
  const mPrev = method === "GET" && sub.match(/^\/mcp-proposals\/([^/]+)\/preview$/);
  if (mPrev) return inv("cmd_preview_mcp_proposal", { documentId, proposalId: decodeURIComponent(mPrev[1]) });
  const mDec = method === "POST" && sub.match(/^\/mcp-proposals\/([^/]+)\/decide$/);
  if (mDec) return inv("cmd_decide_mcp_proposal", { documentId, proposalId: decodeURIComponent(mDec[1]), decision: body.decision, expectedDocumentRevision: body.expected_document_revision ?? null, approvalToken: body.approval_token ?? null });
  const mDiff = method === "GET" && sub.match(/^\/versions\/([^/]+)\/diff$/);
  if (mDiff) return inv("cmd_get_version_diff", { documentId, versionId: decodeURIComponent(mDiff[1]) });
  const mRest = method === "POST" && sub.match(/^\/versions\/([^/]+)\/restore$/);
  if (mRest) return inv("cmd_restore_version", { documentId, versionId: decodeURIComponent(mRest[1]), expectedRevision: body.expected_document_revision, approved: Boolean(body.approved) });
  throw new ApiClientError(404, "TAURI_UNSUPPORTED_ROUTE", `Unsupported desktop IPC route: ${method} /api/v1/documents/${documentId}${sub}`);
}
