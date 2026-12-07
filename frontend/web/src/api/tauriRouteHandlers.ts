/**
 * Document-scoped route dispatch table for `TauriTransport`.
 * Kept separate from `tauriTransport.ts` to respect Gate 9 LOC limits.
 */

import { ApiClientError } from "./transport";

export type TauriInvokeFn = <R>(cmd: string, args?: Record<string, unknown>) => Promise<R>;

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
  switch (key) {
    case "GET ":
      return inv("cmd_get_document", { documentId });
    case "DELETE ": {
      const rawRev = body.expected_document_revision ?? sp.get("expected_document_revision");
      return inv("cmd_delete_document", {
        documentId,
        expectedDocumentRevision: rawRev !== null && rawRev !== undefined ? Number(rawRev) : undefined,
        approvalToken: body.approval_token ?? null
      });
    }
    case "POST /delete-approval":
      return inv("cmd_request_delete_approval", {
        documentId,
        expectedDocumentRevision: body.expected_document_revision
      });
    case "POST /reset-sample":
      return inv("cmd_reset_sample", { documentId });
    case "POST /save-copy":
      return inv("cmd_save_copy", { documentId, title: body?.title ?? null });
    case "GET /layout": {
      const layoutData = await inv<Record<string, unknown>>("cmd_layout_document", { documentId });
      if (layoutData.document) return layoutData as T;
      const docData = await inv<{ document?: unknown }>("cmd_get_document", { documentId });
      return {
        api_version: "v1",
        topology_fingerprint: "",
        full_fingerprint: "",
        ...layoutData,
        document: docData.document ?? docData
      } as T;
    }
    case "POST /layout-patch":
      return inv("cmd_apply_layout_patch", {
        documentId,
        expectedRevision: body.expected_document_revision,
        patch: body.patch
      });
    case "POST /topology-patch":
      return inv("cmd_apply_topology_patch", {
        documentId,
        expectedRevision: body.expected_document_revision,
        patch: body.patch,
        approveDestructive: Boolean(body.approve_destructive)
      });
    case "POST /commands/add-element":
      return inv("cmd_add_element_atomic", { documentId, request: body });
    case "POST /commands/auto-layout":
      return inv("cmd_auto_layout_atomic", { documentId, request: body });
    case "GET /versions":
      return inv("cmd_list_versions", { documentId });
    case "POST /export":
      return inv("cmd_export_artifact", {
        documentId,
        format: body.format,
        theme: body.theme ?? "aws_official",
        scale: body.scale ?? 1.0,
        strictAws: Boolean(body.strict_aws),
        pageId: body.page_id ?? null
      });
    case "GET /workbench/terraform":
      return inv("cmd_generate_terraform", {
        documentId,
        format: sp.get("format") ?? "terraform",
        pageId: sp.get("page_id") ?? null
      });
    case "GET /workbench/pricing": {
      const data = await inv<Record<string, unknown>>("cmd_estimate_pricing", { documentId });
      return ("pricing" in data ? data : { pricing: data }) as T;
    }
    case "POST /workbench/simulate": {
      const data = await inv<Record<string, unknown>>("cmd_simulate", {
        documentId,
        seed: body.seed ?? 42
      });
      return { simulation: data.simulation ?? data.run, provenance: data.provenance } as T;
    }
    case "GET /review": {
      const raw = sp.get("budget");
      const budget = raw !== null && raw !== "" ? Number(raw) : null;
      return inv("cmd_review_document", {
        documentId,
        budget: Number.isFinite(budget) ? budget : null,
        strict: sp.get("strict") === "true",
        includeNotApplicable: sp.get("include_not_applicable") === "true"
      });
    }
    case "POST /review/autofix-preview":
      return inv("cmd_preview_autofix", {
        documentId,
        findingId: body.finding_id,
        monthlyBudgetUsd: body.monthly_budget_usd ?? null,
        pageId: body.page_id ?? null
      });
    case "POST /iac/validate":
      return inv("cmd_validate_iac", {
        documentId,
        files: body.files ?? null,
        pageId: body.page_id ?? null
      });
    case "POST /drift/compare":
      return inv("cmd_compare_drift", {
        documentId,
        sourceKind: body.source_kind,
        sourceId: body.source_id ?? null,
        content: body.content,
        policy: body.policy ?? null
      });
    case "GET /ai/messages": {
      const raw = sp.get("limit");
      const limit = raw ? Number(raw) : 100;
      const data = await inv<unknown>("cmd_list_chat_messages", {
        documentId,
        limit: Number.isFinite(limit) ? limit : 100
      });
      return (Array.isArray(data) ? { document_id: documentId, messages: data } : data) as T;
    }
    case "DELETE /ai/messages":
      return inv("cmd_clear_chat_messages", { documentId });
    case "POST /ai/propose":
      return inv("cmd_ai_propose", buildAiProposeArgs(documentId, false, body));
    case "POST /ai/commit":
      return inv("cmd_ai_commit", {
        documentId,
        proposalId: body.proposal_id,
        expectedDocumentRevision: body.expected_document_revision,
        expectedTopologyFingerprint: body.expected_topology_fingerprint,
        approved: Boolean(body.approved)
      });
    case "GET /mcp-proposals":
      return inv("cmd_list_mcp_proposals", { documentId });
    default: {
      const mcpPreviewMatch = sub.match(/^\/mcp-proposals\/([^/]+)\/preview$/);
      if (method === "GET" && mcpPreviewMatch) {
        return inv("cmd_preview_mcp_proposal", {
          documentId,
          proposalId: decodeURIComponent(mcpPreviewMatch[1])
        });
      }
      const mcpDecideMatch = sub.match(/^\/mcp-proposals\/([^/]+)\/decide$/);
      if (method === "POST" && mcpDecideMatch) {
        return inv("cmd_decide_mcp_proposal", {
          documentId,
          proposalId: decodeURIComponent(mcpDecideMatch[1]),
          decision: body.decision,
          expectedDocumentRevision: body.expected_document_revision ?? null,
          approvalToken: body.approval_token ?? null
        });
      }
      const versionDiffMatch = sub.match(/^\/versions\/([^/]+)\/diff$/);
      if (method === "GET" && versionDiffMatch) {
        return inv("cmd_get_version_diff", {
          documentId,
          versionId: decodeURIComponent(versionDiffMatch[1])
        });
      }
      const restoreMatch = sub.match(/^\/versions\/([^/]+)\/restore$/);
      if (method === "POST" && restoreMatch) {
        return inv("cmd_restore_version", {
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
