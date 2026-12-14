/**
 * Document, atomic canvas command, layout/topology patch, version history, and export API port.
 */

import { createDocumentReadApi } from "./documentReadApi";
import { createDocumentWriteApi } from "./documentWriteApi";
import type { SseSubscriptionOptions, TransportPort } from "./transport";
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
  DuplicateElementsRequest,
  DuplicateElementsResponse,
  ExportArtifactResponse,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  HealthResponse,
  HistoryCursorDto,
  LayoutPatchRequestPayload,
  LayoutResult,
  MoveNodeParentRequest,
  PageMutationResponse,
  ResolvedTheme,
  RestoreVersionResponse,
  SampleId,
  SseEnvelope,
  ThemePreset,
  TopologyPatchRequestPayload,
  UndoRedoResponse,
  ValidationReport,
  VersionDiffResponseDto,
  VersionListResponseDto,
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
    summary?: string,
    options?: { approveDestructive?: boolean; approvalToken?: ApprovalTokenDto | null }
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
  duplicateElementsAtomic(docId: string, payload: DuplicateElementsRequest): Promise<DuplicateElementsResponse>;
  listVersions(docId: string): Promise<VersionSummary[]>;
  listVersionHistory?(docId: string): Promise<VersionListResponseDto>;
  getCachedHistoryCursor?(docId: string): HistoryCursorDto | null;
  getVersionDiff(docId: string, versionId: string): Promise<VersionDiffResponseDto>;
  restoreVersion(
    docId: string,
    versionId: string,
    expectedRevision: number,
    activePageId?: string
  ): Promise<RestoreVersionResponse>;
  undoDocument(docId: string, expectedRevision: number, activePageId?: string): Promise<UndoRedoResponse>;
  redoDocument(docId: string, expectedRevision: number, activePageId?: string): Promise<UndoRedoResponse>;
  exportArtifact(
    docId: string,
    format: ExportFormat,
    options?: {
      theme?: ExportThemePreset | ThemePreset | ResolvedTheme;
      scale?: number;
      strictAws?: boolean;
      pageId?: string;
    }
  ): Promise<ExportArtifactResponse>;
  exportBundle(
    docId: string,
    options?: {
      format?: ExportBundleFormat;
      theme?: ExportThemePreset | ThemePreset | ResolvedTheme;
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
  return {
    ...createDocumentReadApi(transport),
    ...createDocumentWriteApi(transport)
  };
}
