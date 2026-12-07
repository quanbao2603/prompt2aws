/**
 * Document lifecycle actions: duplicate/save-copy, approval-gated delete,
 * file import, and artifact export.
 */

import { useCallback, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import { triggerArtifactDownload, type LocalCanvasApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  ExportFormat,
  LayoutResult,
  ResolvedTheme,
  WorkbenchTab
} from "../api/types";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export interface UseDocumentLifecycleActionsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  activeDocId: string;
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  commitDocState: (
    docId: string,
    doc: ArchitectureDocument,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null,
    opts?: CommitDocOptions
  ) => void;
  setDocuments: Dispatch<SetStateAction<DocumentSummary[]>>;
  setRedoStack: Dispatch<SetStateAction<string[]>>;
  loadDocument: (docId: string) => Promise<void>;
  refreshDocLists: (docId: string) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  isExampleId: (id: string) => boolean;
  runBusy: (fn: () => Promise<void>) => Promise<void>;
  showInfo: (msg: string) => void;
}

export function useDocumentLifecycleActions({
  api,
  resolvedTheme,
  activeDocId,
  latestDocRef,
  enqueueWrite,
  commitDocState,
  setDocuments,
  setRedoStack,
  loadDocument,
  refreshDocLists,
  refreshAll,
  onSwitchTab,
  isExampleId,
  runBusy,
  showInfo
}: UseDocumentLifecycleActionsOptions) {
  const handleDuplicateDocument = useCallback(
    (docId: string, title?: string) =>
      docId
        ? runBusy(async () => {
            const res = await api.saveCopy(docId, title);
            commitDocState(
              res.summary.id,
              res.document,
              res.summary.document_revision,
              res.topology_fingerprint,
              res.full_fingerprint,
              res.layouts[0] ?? null,
              { selectDoc: true, clearSelection: true, fit: true }
            );
            onSwitchTab("canvas");
            await refreshDocLists(res.summary.id);
            showInfo(`Saved persistent copy "${res.summary.title}" — all edits survive reload.`);
          })
        : Promise.resolve(),
    [api, commitDocState, onSwitchTab, refreshDocLists, runBusy, showInfo]
  );

  const handleSaveCopy = useCallback(
    () => handleDuplicateDocument(activeDocId),
    [handleDuplicateDocument, activeDocId]
  );

  const handleDeleteDocument = useCallback(
    (docId: string, expectedRevision: number) => {
      if (!docId) return Promise.resolve();
      return enqueueWrite(() =>
        runBusy(async () => {
          const approval = await api.requestDeleteApproval(docId, expectedRevision);
          const deletedRes = await api.deleteDocument(
            docId,
            expectedRevision,
            approval.approval_token
          );
          const nextDocs = await api.listDocuments();
          setDocuments(nextDocs);

          const isDeletingActive =
            docId === activeDocId || docId === latestDocRef.current.docId;
          if (isDeletingActive) {
            setRedoStack([]);
            const nextUserDoc = nextDocs.find((d) => !isExampleId(d.id));
            if (nextUserDoc) {
              await loadDocument(nextUserDoc.id);
            } else {
              await loadDocument("");
              onSwitchTab("canvas");
            }
          }
          showInfo(`Deleted canvas "${deletedRes.deleted.title}".`);
        })
      );
    },
    [
      api,
      activeDocId,
      latestDocRef,
      enqueueWrite,
      runBusy,
      setDocuments,
      setRedoStack,
      isExampleId,
      loadDocument,
      onSwitchTab,
      showInfo
    ]
  );

  const handleFileImport = useCallback(
    (file: File) =>
      runBusy(async () => {
        const text = await file.text();
        const lower = file.name.toLowerCase();
        if (lower.endsWith(".drawio") || lower.endsWith(".xml")) {
          const preview = await api.importDrawio(text, {
            documentId: file.name.replace(/\.[^.]+$/, "").replace(/[^a-zA-Z0-9_-]/g, "_")
          });
          const saved = await api.saveDocument(
            preview.document,
            null,
            `Imported ${file.name} (${preview.fidelity})`
          );
          await refreshAll(saved.document.id);
          showInfo(
            `Imported Draw.io "${file.name}" (${preview.fidelity}, ${preview.warnings.length} warning(s)).`
          );
        } else {
          const fmt = lower.endsWith(".json") ? "json" : "yaml";
          const res = await api.importYaml(text, { format: fmt, save: true });
          await refreshAll(res.summary?.id ?? res.document.meta.id);
          showInfo(`Imported "${file.name}" and validated with Rust schema + AWS rules.`);
        }
        onSwitchTab("canvas");
      }),
    [api, refreshAll, onSwitchTab, runBusy, showInfo]
  );

  const handleExport = useCallback(
    (format: ExportFormat, scale = 1.0) =>
      activeDocId
        ? runBusy(async () => {
            const pageId = latestDocRef.current.pageId;
            const artifact = await api.exportArtifact(activeDocId, format, {
              theme: resolvedTheme,
              scale,
              ...(pageId ? { pageId } : {})
            });
            triggerArtifactDownload(activeDocId, artifact);
            showInfo(`Exported ${format.toUpperCase()} (${artifact.fidelity}) — downloaded file.`);
          })
        : Promise.resolve(),
    [api, activeDocId, latestDocRef, resolvedTheme, runBusy, showInfo]
  );

  return {
    handleDuplicateDocument,
    handleSaveCopy,
    handleDeleteDocument,
    handleFileImport,
    handleExport
  };
}
