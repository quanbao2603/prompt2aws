/**
 * Governance domain API port: Well-Architected review, offline IaC validation, and Drift compare.
 */

import type { HttpTransport } from "./httpTransport";
import type {
  ArchitectureReviewBundle,
  HclValidationReport,
  SourceComparisonBundle
} from "./types";

export interface GovernanceApiPort {
  getReview(
    docId: string,
    options?: { budget?: number; strict?: boolean }
  ): Promise<{ document_id: string; document_revision: number; bundle: ArchitectureReviewBundle }>;
  validateIac(
    docId: string,
    files?: Record<string, string>
  ): Promise<{ document_id: string; files_validated: number; report: HclValidationReport }>;
  compareDrift(
    docId: string,
    req: { source_kind: string; source_id?: string; content: string; policy?: string }
  ): Promise<{
    document_id: string;
    document_revision: number;
    requires_approval: boolean;
    comparison: SourceComparisonBundle;
  }>;
}

export function createGovernanceApi(transport: HttpTransport): GovernanceApiPort {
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
    }
  };
}
