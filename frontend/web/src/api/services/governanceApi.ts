/**
 * Governance domain API port: Well-Architected review, offline IaC validation, and Drift compare.
 */

import { docUrl, postJson, type JsonTransportPort } from "../transport";
import type {
  AiProposalDto,
  ArchitectureReviewBundle,
  AwsWorkloadSummary,
  LiveGovernanceReviewBundle,
  LiveGovernanceSource,
  DriftCompareCloudRequest,
  DriftCompareResponse,
  DriftPreviewDiagramResponse,
  DriftSyncApplyRequest,
  DriftSyncApplyResponse,
  FindingAutoFixPreview,
  HclValidationReport,
  IacImportPreviewResponse,
  UpsertWaiverInput,
  WorkspaceIacFileContentResponse,
  WorkspaceIacFileEntry,
  WorkspaceWaiversResponse
} from "../types";

export interface GovernanceReviewApiPort {
  getReview(
    docId: string,
    options?: { budget?: number; strict?: boolean; pageId?: string }
  ): Promise<{ document_id: string; document_revision: number; bundle: ArchitectureReviewBundle }>;
  listAwsWorkloads?(options?: { region?: string; profile?: string }): Promise<AwsWorkloadSummary[]>;
  reviewAwsLive?(docId: string, options: {
    region?: string;
    profile?: string;
    sources?: LiveGovernanceSource[];
    wa_workload_id?: string;
    wa_lens?: string;
    max_findings?: number;
    budget?: number;
    strict?: boolean;
    include_not_applicable?: boolean;
    page_id?: string;
  }): Promise<{ document_id: string; document_revision: number; bundle: LiveGovernanceReviewBundle }>;
  previewFindingAutofix(
    docId: string,
    findingId: string,
    options?: { monthly_budget_usd?: number; page_id?: string }
  ): Promise<FindingAutoFixPreview>;
  validateIac(
    docId: string,
    files?: Record<string, string>,
    pageId?: string
  ): Promise<{ document_id: string; files_validated: number; report: HclValidationReport }>;
}

export interface DriftSyncApiPort {
  compareDrift(
    docId: string,
    req: { source_kind: string; source_id?: string; content: string; policy?: string; page_id?: string }
  ): Promise<DriftCompareResponse>;
  compareDriftCloud?(docId: string, req: DriftCompareCloudRequest): Promise<DriftCompareResponse>;
  listWorkspaceIacFiles(): Promise<WorkspaceIacFileEntry[]>;
  readWorkspaceIacFile?(relPath: string): Promise<WorkspaceIacFileContentResponse>;
  compareDriftPath(
    docId: string,
    req: { rel_path: string; source_kind?: string; policy?: string; page_id?: string }
  ): Promise<DriftCompareResponse>;
  applyDriftSync(docId: string, payload: DriftSyncApplyRequest): Promise<DriftSyncApplyResponse>;
  previewDriftToDiagram(docId: string, topologyPatch: unknown): Promise<DriftPreviewDiagramResponse>;
  importIacPreview(req: {
    source_kind: string;
    source_id?: string;
    content: string;
  }): Promise<IacImportPreviewResponse>;
}

export interface WorkspaceWaiverApiPort {
  listWorkspaceWaivers(): Promise<WorkspaceWaiversResponse>;
  createWorkspaceWaiver(input: UpsertWaiverInput): Promise<WorkspaceWaiversResponse>;
  updateWorkspaceWaiver(waiverId: string, input: UpsertWaiverInput): Promise<WorkspaceWaiversResponse>;
  deleteWorkspaceWaiver(waiverId: string, confirmed: boolean, documentId?: string): Promise<WorkspaceWaiversResponse>;
}

export interface GovernanceApiPort
  extends GovernanceReviewApiPort,
    DriftSyncApiPort,
    WorkspaceWaiverApiPort {}

export function createGovernanceApi(transport: JsonTransportPort): GovernanceApiPort {
  return {
    listAwsWorkloads: async (o) => {
      const qs = new URLSearchParams();
      if (o?.region) qs.set("region", o.region);
      if (o?.profile) qs.set("profile", o.profile);
      const response = await transport.requestJson<{ workloads?: AwsWorkloadSummary[] }>(
        `/api/v1/governance/aws-workloads${qs.toString() ? `?${qs}` : ""}`
      );
      return response.workloads ?? [];
    },

    reviewAwsLive: (docId, o) => postJson(transport, docUrl(docId, "/review/aws-live"), o),

    getReview(docId, o) {
      const qs = new URLSearchParams();
      if (o?.budget !== undefined && Number.isFinite(o.budget) && o.budget >= 0) qs.set("budget", String(o.budget));
      if (o?.strict) qs.set("strict", "true");
      if (o?.pageId) qs.set("page_id", o.pageId);
      return transport.requestJson(docUrl(docId, `/review${qs.toString() ? `?${qs}` : ""}`));
    },

    async previewFindingAutofix(docId, findingId, o) {
      const raw = await postJson<Record<string, unknown>>(transport, docUrl(docId, "/review/autofix-preview"), {
        finding_id: findingId,
        ...(o?.monthly_budget_usd !== undefined && Number.isFinite(o.monthly_budget_usd) && o.monthly_budget_usd >= 0 ? { monthly_budget_usd: o.monthly_budget_usd } : {}),
        ...(o?.page_id ? { page_id: o.page_id } : {})
      });
      const base = (raw.preview && typeof raw.preview === "object" && "auto_fix" in raw.preview ? raw.preview : raw) as FindingAutoFixPreview;
      return {
        ...base,
        ...(typeof raw.api_version === "string" ? { api_version: raw.api_version } : {}),
        ...(typeof raw.document_id === "string" ? { document_id: raw.document_id } : {}),
        ...(typeof raw.document_revision === "number" ? { document_revision: raw.document_revision } : {}),
        ...(typeof raw.proposal_id === "string" ? { proposal_id: raw.proposal_id } : {}),
        ...(raw.proposal && typeof raw.proposal === "object" ? { proposal: raw.proposal as AiProposalDto } : {})
      };
    },

    validateIac(docId, files, pageId) {
      return postJson(transport, docUrl(docId, "/iac/validate"), {
        ...(files ? { files } : {}),
        ...(pageId ? { page_id: pageId } : {})
      });
    },

    compareDrift(docId, req) {
      return postJson(transport, docUrl(docId, "/drift/compare"), req);
    },

    compareDriftCloud(docId, req) {
      return postJson(transport, docUrl(docId, "/drift/compare-cloud"), req);
    },

    async listWorkspaceIacFiles() {
      const body = await transport.requestJson<{ files?: WorkspaceIacFileEntry[] }>(
        "/api/v1/workspace/iac-files"
      );
      return body.files ?? [];
    },

    readWorkspaceIacFile(relPath) {
      const qs = new URLSearchParams({ rel_path: relPath });
      return transport.requestJson<WorkspaceIacFileContentResponse>(
        `/api/v1/workspace/iac-files/content?${qs.toString()}`
      );
    },

    compareDriftPath(docId, req) {
      return postJson(transport, docUrl(docId, "/drift/compare-path"), req);
    },

    applyDriftSync(docId, payload) {
      return postJson(transport, docUrl(docId, "/drift/sync-apply"), payload);
    },

    previewDriftToDiagram(docId, topologyPatch) {
      return postJson(transport, docUrl(docId, "/drift/preview-diagram"), { topology_patch: topologyPatch });
    },

    listWorkspaceWaivers() {
      return transport.requestJson("/api/v1/workspace/waivers");
    },

    createWorkspaceWaiver(input) {
      return postJson(transport, "/api/v1/workspace/waivers", input);
    },

    updateWorkspaceWaiver(waiverId, input) {
      return transport.requestJson(`/api/v1/workspace/waivers/${encodeURIComponent(waiverId)}`, {
        method: "PUT",
        body: JSON.stringify(input)
      });
    },

    deleteWorkspaceWaiver(waiverId, confirmed, documentId) {
      const qs = new URLSearchParams({ confirm: confirmed ? "true" : "false" });
      if (documentId) qs.set("document_id", documentId);
      return transport.requestJson(`/api/v1/workspace/waivers/${encodeURIComponent(waiverId)}?${qs}`, {
        method: "DELETE"
      });
    },

    importIacPreview(req) {
      return postJson<IacImportPreviewResponse>(transport, "/api/v1/import/iac-preview", req);
    }
  };
}
