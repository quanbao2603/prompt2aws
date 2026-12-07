/**
 * Governance domain API port: Well-Architected review, offline IaC validation, and Drift compare.
 */

import type { TransportPort } from "./transport";
import type {
  AiProposalDto,
  ArchitectureReviewBundle,
  DriftCompareResponse,
  DriftSyncApplyRequest,
  DriftSyncApplyResponse,
  FindingAutoFixPreview,
  HclValidationReport,
  IacImportPreviewResponse,
  WorkspaceIacFileEntry
} from "./types";

export interface GovernanceApiPort {
  getReview(
    docId: string,
    options?: { budget?: number; strict?: boolean }
  ): Promise<{ document_id: string; document_revision: number; bundle: ArchitectureReviewBundle }>;
  previewFindingAutofix(
    docId: string,
    findingId: string,
    options?: { monthly_budget_usd?: number; page_id?: string }
  ): Promise<FindingAutoFixPreview>;
  validateIac(
    docId: string,
    files?: Record<string, string>
  ): Promise<{ document_id: string; files_validated: number; report: HclValidationReport }>;
  compareDrift(
    docId: string,
    req: { source_kind: string; source_id?: string; content: string; policy?: string }
  ): Promise<DriftCompareResponse>;
  listWorkspaceIacFiles(): Promise<WorkspaceIacFileEntry[]>;
  compareDriftPath(
    docId: string,
    req: { rel_path: string; source_kind?: string; policy?: string }
  ): Promise<DriftCompareResponse>;
  applyDriftSync(docId: string, payload: DriftSyncApplyRequest): Promise<DriftSyncApplyResponse>;
  importIacPreview(req: {
    source_kind: string;
    source_id?: string;
    content: string;
  }): Promise<IacImportPreviewResponse>;
}

export function createGovernanceApi(transport: TransportPort): GovernanceApiPort {
  return {
    getReview(docId, options) {
      const qs = new URLSearchParams();
      if (options?.budget !== undefined && Number.isFinite(options.budget) && options.budget > 0) {
        qs.set("budget", String(options.budget));
      }
      if (options?.strict) {
        qs.set("strict", "true");
      }
      const suffix = qs.toString() ? `?${qs.toString()}` : "";
      return transport.requestJson(
        `/api/v1/documents/${encodeURIComponent(docId)}/review${suffix}`
      );
    },

    async previewFindingAutofix(docId, findingId, options) {
      const raw = await transport.requestJson<Record<string, unknown>>(
        `/api/v1/documents/${encodeURIComponent(docId)}/review/autofix-preview`,
        {
          method: "POST",
          body: JSON.stringify({
            finding_id: findingId,
            ...(options?.monthly_budget_usd !== undefined &&
            Number.isFinite(options.monthly_budget_usd) &&
            options.monthly_budget_usd > 0
              ? { monthly_budget_usd: options.monthly_budget_usd }
              : {}),
            ...(options?.page_id ? { page_id: options.page_id } : {})
          })
        }
      );
      const base = (
        raw.preview && typeof raw.preview === "object" && "auto_fix" in raw.preview
          ? raw.preview
          : raw
      ) as FindingAutoFixPreview;
      return {
        ...base,
        ...(typeof raw.api_version === "string" ? { api_version: raw.api_version } : {}),
        ...(typeof raw.document_id === "string" ? { document_id: raw.document_id } : {}),
        ...(typeof raw.document_revision === "number"
          ? { document_revision: raw.document_revision }
          : {}),
        ...(typeof raw.proposal_id === "string" ? { proposal_id: raw.proposal_id } : {}),
        ...(raw.proposal && typeof raw.proposal === "object"
          ? { proposal: raw.proposal as AiProposalDto }
          : {})
      };
    },

    validateIac(docId, files) {
      return transport.requestJson(`/api/v1/documents/${encodeURIComponent(docId)}/iac/validate`, {
        method: "POST",
        body: JSON.stringify(files ? { files } : {})
      });
    },

    compareDrift(docId, req) {
      return transport.requestJson(`/api/v1/documents/${encodeURIComponent(docId)}/drift/compare`, {
        method: "POST",
        body: JSON.stringify(req)
      });
    },

    async listWorkspaceIacFiles() {
      const body = await transport.requestJson<{ files?: WorkspaceIacFileEntry[] }>(
        "/api/v1/workspace/iac-files"
      );
      return body.files ?? [];
    },

    compareDriftPath(docId, req) {
      return transport.requestJson(
        `/api/v1/documents/${encodeURIComponent(docId)}/drift/compare-path`,
        { method: "POST", body: JSON.stringify(req) }
      );
    },

    applyDriftSync(docId, payload) {
      return transport.requestJson(
        `/api/v1/documents/${encodeURIComponent(docId)}/drift/sync-apply`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    importIacPreview(req) {
      return transport.requestJson<IacImportPreviewResponse>("/api/v1/import/iac-preview", {
        method: "POST",
        body: JSON.stringify(req)
      });
    }
  };
}
