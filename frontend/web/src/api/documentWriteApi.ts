/**
 * Lazy-loaded document write, patch, page mutation, import, version restore, and export endpoints.
 */

import { ApiClientError, docUrl, postJson, type TransportPort } from "./transport";
import type { DocumentApiPort, DocumentMutationResult } from "./documentApi";
import type {
  AddElementResponse,
  AutoLayoutResponse,
  DeleteApprovalResponseDto,
  DeleteDocumentResponseDto,
  DuplicateElementsResponse,
  ExportArtifactResponse,
  ExportThemePreset,
  PageMutationResponse,
  RestoreVersionResponse,
  UndoRedoResponse,
  VersionDiffResponseDto,
  VersionSummary
} from "./types";

export type DocumentWriteApiPort = Omit<
  DocumentApiPort,
  "getHealth" | "listDocuments" | "getDocument" | "resetSample" | "getLayout" | "listVersions" | "listVersionHistory" | "getCachedHistoryCursor" | "subscribeEvents"
>;

export function createDocumentWriteApi(transport: TransportPort): DocumentWriteApiPort {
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
    exportArtifact: (docId, format, o) => postDoc<ExportArtifactResponse>(docId, "/export", {
      format,
      theme: normTheme(o?.theme),
      scale: o?.scale ?? 1,
      strict_aws: o?.strictAws ?? false,
      ...(o?.pageId ? { page_id: o.pageId } : {})
    }),
    async exportBundle(docId, o): Promise<Blob> {
      if (!transport.requestArrayBuffer) throw new ApiClientError(501, "TRANSPORT_BINARY_UNSUPPORTED", "Binary export unsupported");
      const buffer = await transport.requestArrayBuffer(docUrl(docId, "/export-bundle"), {
        method: "POST",
        body: JSON.stringify({ format: o?.format ?? "svg_zip", theme: normTheme(o?.theme), scale: o?.scale ?? 1, strict_aws: o?.strictAws ?? false })
      });
      return new Blob([buffer], { type: "application/zip" });
    }
  };
}
