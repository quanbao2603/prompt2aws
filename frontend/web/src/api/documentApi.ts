/**
 * Document, atomic canvas command, layout/topology patch, version history, and export API port.
 */

import type { SseSubscriptionOptions, TransportPort } from "./transport";
import type {
  AddElementRequest,
  AddElementResponse,
  ArchitectureDocument,
  AutoLayoutRequest,
  AutoLayoutResponse,
  DocumentLayoutResponse,
  DocumentSummary,
  ExportArtifactResponse,
  ExportFormat,
  HealthResponse,
  LayoutPatchRequestPayload,
  LayoutResult,
  MoveNodeParentRequest,
  PageMutationResponse,
  ResolvedTheme,
  SampleId,
  SseEnvelope,
  ThemePreset,
  TopologyPatchRequestPayload,
  ValidationReport,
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
  saveCopy(docId: string): Promise<DocumentMutationResult>;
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
  subscribeEvents(
    onEvent: (envelope: SseEnvelope) => void,
    options?: SseSubscriptionOptions
  ): () => void;
}

export function createDocumentApi(transport: TransportPort) {
  return {
    getHealth: () => transport.requestJson<HealthResponse>("/api/v1/health"),

    async listDocuments(): Promise<DocumentSummary[]> {
      const body = await transport.requestJson<{ documents: DocumentSummary[] }>("/api/v1/documents");
      return body.documents;
    },

    async getDocument(docId: string): Promise<ArchitectureDocument> {
      const body = await transport.requestJson<{ document: ArchitectureDocument }>(
        `/api/v1/documents/${encodeURIComponent(docId)}`
      );
      return body.document;
    },

    saveDocument(
      document: ArchitectureDocument,
      expectedDocumentRevision: number | null,
      summary?: string
    ) {
      return transport.requestJson<{ document: DocumentSummary; version: VersionSummary }>(
        "/api/v1/documents",
        {
          method: "POST",
          body: JSON.stringify({
            expected_document_revision: expectedDocumentRevision,
            document,
            summary
          })
        }
      );
    },

    createFromSample(sampleId: SampleId, options?: { documentId?: string; title?: string }) {
      return transport.requestJson<DocumentMutationResult>("/api/v1/documents/from-sample", {
        method: "POST",
        body: JSON.stringify({
          sample_id: sampleId,
          document_id: options?.documentId,
          title: options?.title
        })
      });
    },

    resetSample(docId: string) {
      return transport.requestJson<DocumentMutationResult & { reset: boolean }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/reset-sample`,
        { method: "POST" }
      );
    },

    saveCopy(docId: string) {
      return transport.requestJson<DocumentMutationResult>(
        `/api/v1/documents/${encodeURIComponent(docId)}/save-copy`,
        { method: "POST" }
      );
    },

    importYaml(
      content: string,
      options?: { format?: "yaml" | "json"; save?: boolean; documentIdOverride?: string }
    ) {
      return transport.requestJson<{
        document: ArchitectureDocument;
        validation: ValidationReport;
        summary?: DocumentSummary | null;
        saved: boolean;
      }>("/api/v1/documents/import-yaml", {
        method: "POST",
        body: JSON.stringify({
          content,
          format: options?.format ?? "yaml",
          save: options?.save ?? true,
          document_id_override: options?.documentIdOverride
        })
      });
    },

    importDrawio(xml: string, options?: { documentId?: string; pageName?: string }) {
      return transport.requestJson<{
        requires_approval: boolean;
        fidelity: string;
        warnings: Array<{ code?: string; message: string } | string>;
        validation: ValidationReport;
        document: ArchitectureDocument;
      }>("/api/v1/import/drawio", {
        method: "POST",
        body: JSON.stringify({
          xml,
          document_id: options?.documentId,
          page_name: options?.pageName
        })
      });
    },

    getLayout(docId: string, pageId?: string) {
      const qs = pageId ? `?page_id=${encodeURIComponent(pageId)}` : "";
      return transport.requestJson<DocumentLayoutResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/layout${qs}`
      );
    },

    addPage(docId: string, expectedRevision: number, name: string, direction?: string) {
      return transport.requestJson<PageMutationResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/pages`,
        {
          method: "POST",
          body: JSON.stringify({
            expected_document_revision: expectedRevision,
            name,
            ...(direction ? { direction } : {})
          })
        }
      );
    },

    renamePage(docId: string, pageId: string, expectedRevision: number, name: string) {
      return transport.requestJson<PageMutationResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/pages/${encodeURIComponent(pageId)}`,
        {
          method: "PATCH",
          body: JSON.stringify({ expected_document_revision: expectedRevision, name })
        }
      );
    },

    deletePage(docId: string, pageId: string, expectedRevision: number, approved = false) {
      return transport.requestJson<PageMutationResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/pages/${encodeURIComponent(pageId)}`,
        {
          method: "DELETE",
          body: JSON.stringify({ expected_document_revision: expectedRevision, approved })
        }
      );
    },

    applyLayoutPatch(docId: string, payload: LayoutPatchRequestPayload) {
      return transport.requestJson<Omit<DocumentMutationResult, "validation">>(
        `/api/v1/documents/${encodeURIComponent(docId)}/layout-patch`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    applyTopologyPatch(docId: string, payload: TopologyPatchRequestPayload) {
      return transport.requestJson<DocumentMutationResult>(
        `/api/v1/documents/${encodeURIComponent(docId)}/topology-patch`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    addElementAtomic(docId: string, payload: AddElementRequest) {
      return transport.requestJson<AddElementResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/commands/add-element`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    moveNodeParentAtomic(docId: string, payload: MoveNodeParentRequest) {
      return transport.requestJson<DocumentMutationResult>(
        `/api/v1/documents/${encodeURIComponent(docId)}/commands/move-node-parent`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    autoLayoutAtomic(docId: string, payload: AutoLayoutRequest) {
      return transport.requestJson<AutoLayoutResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/commands/auto-layout`,
        { method: "POST", body: JSON.stringify(payload) }
      );
    },

    async listVersions(docId: string): Promise<VersionSummary[]> {
      const body = await transport.requestJson<{ versions: VersionSummary[] }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/versions`
      );
      return body.versions;
    },

    restoreVersion(docId: string, versionId: string, expectedRevision: number) {
      return transport.requestJson<{ document: ArchitectureDocument; version: VersionSummary }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/versions/${encodeURIComponent(versionId)}/restore`,
        {
          method: "POST",
          body: JSON.stringify({
            expected_document_revision: expectedRevision,
            approved: true
          })
        }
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
      return transport.requestJson<ExportArtifactResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/export`,
        {
          method: "POST",
          body: JSON.stringify({
            format,
            theme: backendTheme,
            scale: options?.scale ?? 1.0,
            strict_aws: options?.strictAws ?? false,
            ...(options?.pageId ? { page_id: options.pageId } : {})
          })
        }
      );
    }
  };
}
