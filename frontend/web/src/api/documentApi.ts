/**
 * Document, atomic canvas command, layout/topology patch, version history, and export API port.
 */

import { ApiClientError, type SseSubscriptionOptions, type TransportPort } from "./transport";
import type {
  AddElementRequest,
  AddElementResponse,
  ApprovalTokenDto,
  ArchitectureDocument,
  AutoLayoutRequest,
  AutoLayoutResponse,
  DeleteApprovalResponseDto,
  DeleteDocumentResponseDto,
  DocumentLayoutResponse,
  DocumentSummary,
  ExportArtifactResponse,
  ExportBundleFormat,
  ExportFormat,
  HealthResponse,
  LayoutPatchRequestPayload,
  LayoutResult,
  MoveNodeParentRequest,
  PageMutationResponse,
  ResolvedTheme,
  SampleId,
  SaveCopyRequestDto,
  SseEnvelope,
  ThemePreset,
  TopologyPatchRequestPayload,
  ValidationReport,
  VersionDiffResponseDto,
  VersionSummary
} from "./types";

export interface DocumentMutationResult {
  document: ArchitectureDocument;
  topology_fingerprint: string;
  full_fingerprint: string;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  layouts: LayoutResult[];
}

export interface DocumentApiPort {
  getHealth(): Promise<HealthResponse>;
  listDocuments(): Promise<DocumentSummary[]>;
  getDocument(docId: string): Promise<ArchitectureDocument>;
  saveDocument(
    document: ArchitectureDocument,
    expectedDocumentRevision: number | null,
    summary?: string
  ): Promise<{ document: DocumentSummary; version: VersionSummary }>;
  createFromSample(
    sampleId: SampleId,
    options?: { documentId?: string; title?: string }
  ): Promise<DocumentMutationResult>;
  resetSample(docId: string): Promise<DocumentMutationResult & { reset: boolean }>;
  saveCopy(docId: string, title?: string): Promise<DocumentMutationResult>;
  requestDeleteApproval(docId: string, expectedRevision: number): Promise<DeleteApprovalResponseDto>;
  deleteDocument(
    docId: string,
    expectedRevision: number,
    approvalToken: ApprovalTokenDto | null
  ): Promise<DeleteDocumentResponseDto>;
  importYaml(
    content: string,
    options?: { format?: "yaml" | "json"; save?: boolean; documentIdOverride?: string }
  ): Promise<{
    document: ArchitectureDocument;
    validation: ValidationReport;
    summary?: DocumentSummary | null;
    saved: boolean;
  }>;
  importDrawio(
    xml: string,
    options?: { documentId?: string; pageName?: string }
  ): Promise<{
    requires_approval: boolean;
    fidelity: string;
    warnings: Array<{ code?: string; message: string } | string>;
    validation: ValidationReport;
    document: ArchitectureDocument;
  }>;
  getLayout(docId: string, pageId?: string): Promise<DocumentLayoutResponse>;
  addPage(
    docId: string,
    expectedRevision: number,
    name: string,
    direction?: string
  ): Promise<PageMutationResponse>;
  renamePage(
    docId: string,
    pageId: string,
    expectedRevision: number,
    name: string
  ): Promise<PageMutationResponse>;
  deletePage(
    docId: string,
    pageId: string,
    expectedRevision: number,
    approved?: boolean
  ): Promise<PageMutationResponse>;
  applyLayoutPatch(
    docId: string,
    payload: LayoutPatchRequestPayload
  ): Promise<Omit<DocumentMutationResult, "validation">>;
  applyTopologyPatch(
    docId: string,
    payload: TopologyPatchRequestPayload
  ): Promise<DocumentMutationResult>;
  addElementAtomic(docId: string, payload: AddElementRequest): Promise<AddElementResponse>;
  moveNodeParentAtomic(docId: string, payload: MoveNodeParentRequest): Promise<DocumentMutationResult>;
  autoLayoutAtomic(docId: string, payload: AutoLayoutRequest): Promise<AutoLayoutResponse>;
  listVersions(docId: string): Promise<VersionSummary[]>;
  getVersionDiff(docId: string, versionId: string): Promise<VersionDiffResponseDto>;
  restoreVersion(
    docId: string,
    versionId: string,
    expectedRevision: number
  ): Promise<{ document: ArchitectureDocument; version: VersionSummary }>;
  exportArtifact(
    docId: string,
    format: ExportFormat,
    options?: {
      theme?: ThemePreset | ResolvedTheme;
      scale?: number;
      strictAws?: boolean;
      pageId?: string;
    }
  ): Promise<ExportArtifactResponse>;
  exportBundle(
    docId: string,
    options?: {
      format?: ExportBundleFormat;
      theme?: ThemePreset | ResolvedTheme;
      scale?: number;
      strictAws?: boolean;
    }
  ): Promise<Blob>;
  subscribeEvents(
    onEvent: (envelope: SseEnvelope) => void,
    options?: SseSubscriptionOptions
  ): () => void;
}

export function createDocumentApi(transport: TransportPort) {
  const docPath = (docId: string, sub = "") => `/api/v1/documents/${encodeURIComponent(docId)}${sub}`;
  const reqJson = <T>(path: string, method: string, body?: unknown) =>
    transport.requestJson<T>(path, {
      method,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {})
    });

  return {
    getHealth: () => transport.requestJson<HealthResponse>("/api/v1/health"),

    async listDocuments(): Promise<DocumentSummary[]> {
      return (await transport.requestJson<{ documents: DocumentSummary[] }>("/api/v1/documents")).documents;
    },

    async getDocument(docId: string): Promise<ArchitectureDocument> {
      return (await transport.requestJson<{ document: ArchitectureDocument }>(docPath(docId))).document;
    },

    saveDocument(
      document: ArchitectureDocument,
      expectedDocumentRevision: number | null,
      summary?: string
    ) {
      return reqJson<{ document: DocumentSummary; version: VersionSummary }>(
        "/api/v1/documents",
        "POST",
        { expected_document_revision: expectedDocumentRevision, document, summary }
      );
    },

    createFromSample(sampleId: SampleId, options?: { documentId?: string; title?: string }) {
      return reqJson<DocumentMutationResult>("/api/v1/documents/from-sample", "POST", {
        sample_id: sampleId,
        document_id: options?.documentId,
        title: options?.title
      });
    },

    resetSample(docId: string) {
      return reqJson<DocumentMutationResult & { reset: boolean }>(docPath(docId, "/reset-sample"), "POST");
    },

    saveCopy(docId: string, title?: string) {
      const trimmed = title?.trim();
      const body: SaveCopyRequestDto | undefined = trimmed ? { title: trimmed } : undefined;
      return reqJson<DocumentMutationResult>(docPath(docId, "/save-copy"), "POST", body);
    },

    requestDeleteApproval(docId: string, expectedRevision: number) {
      return reqJson<DeleteApprovalResponseDto>(docPath(docId, "/delete-approval"), "POST", {
        expected_document_revision: expectedRevision
      });
    },

    deleteDocument(
      docId: string,
      expectedRevision: number,
      approvalToken: ApprovalTokenDto | null
    ) {
      return reqJson<DeleteDocumentResponseDto>(docPath(docId), "DELETE", {
        expected_document_revision: expectedRevision,
        approval_token: approvalToken
      });
    },

    importYaml(
      content: string,
      options?: { format?: "yaml" | "json"; save?: boolean; documentIdOverride?: string }
    ) {
      return reqJson<{
        document: ArchitectureDocument;
        validation: ValidationReport;
        summary?: DocumentSummary | null;
        saved: boolean;
      }>("/api/v1/documents/import-yaml", "POST", {
        content,
        format: options?.format ?? "yaml",
        save: options?.save ?? true,
        document_id_override: options?.documentIdOverride
      });
    },

    importDrawio(xml: string, options?: { documentId?: string; pageName?: string }) {
      return reqJson<{
        requires_approval: boolean;
        fidelity: string;
        warnings: Array<{ code?: string; message: string } | string>;
        validation: ValidationReport;
        document: ArchitectureDocument;
      }>("/api/v1/import/drawio", "POST", {
        xml,
        document_id: options?.documentId,
        page_name: options?.pageName
      });
    },

    getLayout(docId: string, pageId?: string) {
      const qs = pageId ? `?page_id=${encodeURIComponent(pageId)}` : "";
      return transport.requestJson<DocumentLayoutResponse>(docPath(docId, `/layout${qs}`));
    },

    addPage(docId: string, expectedRevision: number, name: string, direction?: string) {
      return reqJson<PageMutationResponse>(docPath(docId, "/pages"), "POST", {
        expected_document_revision: expectedRevision,
        name,
        ...(direction ? { direction } : {})
      });
    },

    renamePage(docId: string, pageId: string, expectedRevision: number, name: string) {
      return reqJson<PageMutationResponse>(
        docPath(docId, `/pages/${encodeURIComponent(pageId)}`),
        "PATCH",
        { expected_document_revision: expectedRevision, name }
      );
    },

    deletePage(docId: string, pageId: string, expectedRevision: number, approved = false) {
      return reqJson<PageMutationResponse>(
        docPath(docId, `/pages/${encodeURIComponent(pageId)}`),
        "DELETE",
        { expected_document_revision: expectedRevision, approved }
      );
    },

    applyLayoutPatch(docId: string, payload: LayoutPatchRequestPayload) {
      return reqJson<Omit<DocumentMutationResult, "validation">>(
        docPath(docId, "/layout-patch"),
        "POST",
        payload
      );
    },

    applyTopologyPatch(docId: string, payload: TopologyPatchRequestPayload) {
      return reqJson<DocumentMutationResult>(docPath(docId, "/topology-patch"), "POST", payload);
    },

    addElementAtomic(docId: string, payload: AddElementRequest) {
      return reqJson<AddElementResponse>(docPath(docId, "/commands/add-element"), "POST", payload);
    },

    moveNodeParentAtomic(docId: string, payload: MoveNodeParentRequest) {
      return reqJson<DocumentMutationResult>(
        docPath(docId, "/commands/move-node-parent"),
        "POST",
        payload
      );
    },

    autoLayoutAtomic(docId: string, payload: AutoLayoutRequest) {
      return reqJson<AutoLayoutResponse>(docPath(docId, "/commands/auto-layout"), "POST", payload);
    },

    async listVersions(docId: string): Promise<VersionSummary[]> {
      return (await transport.requestJson<{ versions: VersionSummary[] }>(docPath(docId, "/versions"))).versions;
    },

    getVersionDiff(docId: string, versionId: string) {
      return transport.requestJson<VersionDiffResponseDto>(
        docPath(docId, `/versions/${encodeURIComponent(versionId)}/diff`)
      );
    },

    restoreVersion(docId: string, versionId: string, expectedRevision: number) {
      return reqJson<{ document: ArchitectureDocument; version: VersionSummary }>(
        docPath(docId, `/versions/${encodeURIComponent(versionId)}/restore`),
        "POST",
        { expected_document_revision: expectedRevision, approved: true }
      );
    },

    exportArtifact(
      docId: string,
      format: ExportFormat,
      options?: {
        theme?: ThemePreset | ResolvedTheme;
        scale?: number;
        strictAws?: boolean;
        pageId?: string;
      }
    ) {
      const backendTheme = options?.theme === "light" ? "aws_official" : "dark";
      return reqJson<ExportArtifactResponse>(docPath(docId, "/export"), "POST", {
        format,
        theme: backendTheme,
        scale: options?.scale ?? 1.0,
        strict_aws: options?.strictAws ?? false,
        ...(options?.pageId ? { page_id: options.pageId } : {})
      });
    },

    async exportBundle(
      docId: string,
      options?: {
        format?: ExportBundleFormat;
        theme?: ThemePreset | ResolvedTheme;
        scale?: number;
        strictAws?: boolean;
      }
    ): Promise<Blob> {
      if (!transport.requestArrayBuffer) {
        throw new ApiClientError(
          501,
          "TRANSPORT_BINARY_UNSUPPORTED",
          "Transport does not support binary ZIP bundle downloads"
        );
      }
      const backendTheme = options?.theme === "light" ? "aws_official" : "dark";
      const buffer = await transport.requestArrayBuffer(docPath(docId, "/export-bundle"), {
        method: "POST",
        body: JSON.stringify({
          format: options?.format ?? "svg_zip",
          theme: backendTheme,
          scale: options?.scale ?? 1.0,
          strict_aws: options?.strictAws ?? false
        })
      });
      return new Blob([buffer], { type: "application/zip" });
    }
  };
}
