/**
 * Lazy-loaded document write, patch, page mutation, import, version restore, and export endpoints.
 */

import {
  docUrl,
  postJson,
  requireBinaryTransport,
  type BinaryTransportPort,
  type JsonTransportPort
} from "../transport";
import { DEFAULT_BUNDLE_FORMAT, getExportFormatEntry } from "../exportFormatRegistry";
import type {
  AddElementRequest,
  AddElementResponse,
  ApprovalTokenDto,
  ArchitectureDocument,
  AutoLayoutRequest,
  AutoLayoutResponse,
  DeleteApprovalResponseDto,
  DeleteDocumentResponseDto,
  DocumentMutationResult,
  DocumentSummary,
  DuplicateElementsRequest,
  DuplicateElementsResponse,
  ExportArtifactResponse,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset,
  GenerateSpecResponse,
  ImportMermaidResponse,
  LayoutPatchRequestPayload,
  MoveNodeParentRequest,
  PageMutationResponse,
  ResolvedTheme,
  RestoreVersionResponse,
  SampleId,
  ThemePreset,
  TopologyPatchRequestPayload,
  UndoRedoResponse,
  ValidationReport,
  VersionDiffResponseDto,
  VersionSummary
} from "../types";

export interface DocumentWriteApiPort {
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
  importMermaid(
    mermaid: string,
    options?: { documentId?: string; pageName?: string }
  ): Promise<ImportMermaidResponse>;
  generateArchitectureSpec(
    docId: string,
    options?: {
      mode?: "offline" | "ai";
      pageId?: string;
      region?: string;
      modelProfileId?: string;
      provider?: string;
      model?: string;
    }
  ): Promise<GenerateSpecResponse>;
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
}

export function createDocumentWriteApi(
  transport: JsonTransportPort & Partial<BinaryTransportPort>,
  binary?: BinaryTransportPort
): DocumentWriteApiPort {
  const send = <T>(path: string, method: string, body?: unknown) =>
    transport.requestJson<T>(path, {
      method,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {})
    });
  const normTheme = (t?: string): ExportThemePreset =>
    t === "aws_official" || t === "minimal_bw" || t === "dark" ? t : t === "light" ? "aws_official" : "dark";
  const postDoc = <T>(docId: string, sub: string, body?: unknown) =>
    postJson<T>(transport, docUrl(docId, sub), body);

  return {
    saveDocument: (document, expectedDocumentRevision, summary, options) =>
      postJson<{ document: DocumentMutationResult["summary"]; version: VersionSummary }>(transport, "/api/v1/documents", {
        expected_document_revision: expectedDocumentRevision,
        document,
        summary,
        ...(options?.approveDestructive ? { approve_destructive: true } : {}),
        ...(options?.approvalToken ? { approval_token: options.approvalToken } : {})
      }),
    createFromSample: (sampleId, o) =>
      postJson<DocumentMutationResult>(transport, "/api/v1/documents/from-sample", { sample_id: sampleId, document_id: o?.documentId, title: o?.title }),
    saveCopy: (docId, title) => { const t = title?.trim(); return postDoc<DocumentMutationResult>(docId, "/save-copy", t ? { title: t } : undefined); },
    requestDeleteApproval: (docId, rev) => postDoc<DeleteApprovalResponseDto>(docId, "/delete-approval", { expected_document_revision: rev }),
    deleteDocument: (docId, rev, approvalToken) => send<DeleteDocumentResponseDto>(docUrl(docId), "DELETE", { expected_document_revision: rev, approval_token: approvalToken }),
    importYaml: (content, o) => postJson(transport, "/api/v1/documents/import-yaml", { content, format: o?.format ?? "yaml", save: o?.save ?? true, document_id_override: o?.documentIdOverride }),
    importDrawio: (xml, o) => postJson(transport, "/api/v1/import/drawio", { xml, document_id: o?.documentId, page_name: o?.pageName }),
    importMermaid: (mermaid, o) => postJson(transport, "/api/v1/import/mermaid", { mermaid, document_id: o?.documentId, page_name: o?.pageName }),
    generateArchitectureSpec: (docId, o) =>
      postDoc<GenerateSpecResponse>(docId, "/spec/generate", {
        mode: o?.mode ?? "offline",
        ...(o?.pageId ? { page_id: o.pageId } : {}),
        ...(o?.region ? { region: o.region } : {}),
        ...(o?.modelProfileId ? { model_profile_id: o.modelProfileId } : {}),
        ...(o?.provider ? { provider: o.provider } : {}),
        ...(o?.model ? { model: o.model } : {})
      }),
    addPage: (docId, rev, name, direction) => postDoc<PageMutationResponse>(docId, "/pages", { expected_document_revision: rev, name, ...(direction ? { direction } : {}) }),
    renamePage: (docId, pageId, rev, name) => send<PageMutationResponse>(docUrl(docId, `/pages/${encodeURIComponent(pageId)}`), "PATCH", { expected_document_revision: rev, name }),
    deletePage: (docId, pageId, rev, approved = false) => send<PageMutationResponse>(docUrl(docId, `/pages/${encodeURIComponent(pageId)}`), "DELETE", { expected_document_revision: rev, approved }),
    applyLayoutPatch: (docId, p) => postDoc<Omit<DocumentMutationResult, "validation">>(docId, "/layout-patch", p),
    applyTopologyPatch: (docId, p) => postDoc<DocumentMutationResult>(docId, "/topology-patch", p),
    addElementAtomic: (docId, p) => postDoc<AddElementResponse>(docId, "/commands/add-element", p),
    moveNodeParentAtomic: (docId, p) => postDoc<DocumentMutationResult>(docId, "/commands/move-node-parent", p),
    autoLayoutAtomic: (docId, p) => postDoc<AutoLayoutResponse>(docId, "/commands/auto-layout", p),
    duplicateElementsAtomic: (docId, p) => postDoc<DuplicateElementsResponse>(docId, "/commands/duplicate", p),
    getVersionDiff: (docId, vid) => transport.requestJson<VersionDiffResponseDto>(docUrl(docId, `/versions/${encodeURIComponent(vid)}/diff`)),
    restoreVersion: (docId, vid, rev, activePageId) =>
      postDoc<RestoreVersionResponse>(docId, `/versions/${encodeURIComponent(vid)}/restore`, {
        expected_document_revision: rev,
        approved: true,
        ...(activePageId ? { active_page_id: activePageId } : {})
      }),
    undoDocument: (docId, rev, activePageId) =>
      postDoc<UndoRedoResponse>(docId, "/undo", {
        expected_document_revision: rev,
        ...(activePageId ? { active_page_id: activePageId } : {})
      }),
    redoDocument: (docId, rev, activePageId) =>
      postDoc<UndoRedoResponse>(docId, "/redo", {
        expected_document_revision: rev,
        ...(activePageId ? { active_page_id: activePageId } : {})
      }),
    exportArtifact: (docId, format, o) => {
      const entry = getExportFormatEntry(format);
      return postDoc<ExportArtifactResponse>(docId, entry?.endpoint ?? "/export", {
        format,
        theme: normTheme(o?.theme),
        scale: o?.scale ?? 1,
        strict_aws: o?.strictAws ?? false,
        ...(o?.pageId ? { page_id: o.pageId } : {})
      });
    },
    async exportBundle(docId, o): Promise<Blob> {
      const format = o?.format ?? DEFAULT_BUNDLE_FORMAT;
      const entry = getExportFormatEntry(format);
      const bin = requireBinaryTransport(transport, binary, "Binary export unsupported");
      const buffer = await bin.requestArrayBuffer(docUrl(docId, entry?.endpoint ?? "/export-bundle"), {
        method: "POST",
        body: JSON.stringify({
          format,
          theme: normTheme(o?.theme),
          scale: o?.scale ?? 1,
          strict_aws: o?.strictAws ?? false
        })
      });
      return new Blob([buffer], { type: entry?.mimeType ?? "application/zip" });
    }
  };
}
