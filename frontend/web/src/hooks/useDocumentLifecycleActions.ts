/**
 * Document lifecycle actions: duplicate/save-copy, approval-gated delete,
 * file import, and artifact export.
 */

import { useCallback, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  ExportBundleFormat,
  ExportFormat,
  LayoutResult,
  ResolvedTheme,
  WorkbenchTab
} from "../api/types";
import type { IacImportPreviewState } from "../components/IacImportPreviewModal";
import type { ConflictSource } from "./useConflictRecovery";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export type RunBusyFn = (
  fn: () => Promise<void>,
  getConflictCtx?: () => { source: ConflictSource; docId: string; expectedRevision?: number }
) => Promise<void>;

export interface UseDocumentLifecycleActionsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  activeDocId: string;
  documents: DocumentSummary[];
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
  runBusy: RunBusyFn;
  showInfo: (msg: string) => void;
}

export function useDocumentLifecycleActions({
  api,
  resolvedTheme,
  activeDocId,
  documents,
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
  const [iacImportPreview, setIacImportPreview] = useState<IacImportPreviewState | null>(null);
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
        runBusy(
          async () => {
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
          },
          () => ({ source: "page_mutation", docId, expectedRevision })
        )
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
        const { runFileImportWorkflow } = await import("../canvas/iacImportWorkflow");
        await runFileImportWorkflow(file, {
          api,
          documents,
          refreshAll,
          onSwitchTab,
          showInfo,
          setIacImportPreview
        });
      }),
    [api, documents, refreshAll, onSwitchTab, runBusy, showInfo]
  );

  const handleSelectIacImportKind = useCallback(
    (kind: string) => {
      if (!iacImportPreview) return Promise.resolve();
      const current = iacImportPreview;
      return runBusy(async () => {
        const { selectIacImportKindWorkflow } = await import("../canvas/iacImportWorkflow");
        await selectIacImportKindWorkflow(current, kind, {
          api,
          documents,
          refreshAll,
          onSwitchTab,
          showInfo,
          setIacImportPreview
        });
      });
    },
    [api, documents, iacImportPreview, onSwitchTab, refreshAll, runBusy, showInfo]
  );

  const handleApproveIacImport = useCallback(() => {
    if (!iacImportPreview?.response) return Promise.resolve();
    const current = iacImportPreview;
    return runBusy(async () => {
      const { approveIacImportWorkflow } = await import("../canvas/iacImportWorkflow");
      await approveIacImportWorkflow(current, {
        api,
        documents,
        refreshAll,
        onSwitchTab,
        showInfo,
        setIacImportPreview
      });
    });
  }, [api, documents, iacImportPreview, onSwitchTab, refreshAll, runBusy, showInfo]);

  const closeIacImportPreview = useCallback(() => setIacImportPreview(null), []);

  const handleExport = useCallback(
    (format: ExportFormat, scale = 1.0) =>
      activeDocId
        ? runBusy(async () => {
            const pageId = latestDocRef.current.pageId;
            const [artifact, { triggerArtifactDownload }] = await Promise.all([
              api.exportArtifact(activeDocId, format, {
                theme: resolvedTheme,
                scale,
                ...(pageId ? { pageId } : {})
              }),
              import("../api/artifactDownload")
            ]);
            triggerArtifactDownload(activeDocId, artifact);
            const warnCount = artifact.validation?.issues?.length ?? 0;
            const warnNote = warnCount > 0 ? ` (${warnCount} validation notice(s))` : "";
            showInfo(
              `Exported ${format.toUpperCase()} (${artifact.fidelity})${warnNote} — downloaded file.`
            );
          })
        : Promise.resolve(),
    [api, activeDocId, latestDocRef, resolvedTheme, runBusy, showInfo]
  );

  const handleExportBundle = useCallback(
    (format: ExportBundleFormat, scale = 1.0) =>
      activeDocId
        ? runBusy(async () => {
            const [blob, { downloadBlobArtifact }] = await Promise.all([
              api.exportBundle(activeDocId, {
                format,
                theme: resolvedTheme,
                scale
              }),
              import("../api/artifactDownload")
            ]);
            const suffix = format === "png_zip" ? "png-bundle.zip" : "svg-bundle.zip";
            downloadBlobArtifact(blob, `${activeDocId}-${suffix}`);
            showInfo(`Exported ${format.toUpperCase()} bundle — downloaded ${activeDocId}-${suffix}.`);
          })
        : Promise.resolve(),
    [api, activeDocId, resolvedTheme, runBusy, showInfo]
  );

  return {
    iacImportPreview,
    handleDuplicateDocument,
    handleSaveCopy,
    handleDeleteDocument,
    handleFileImport,
    handleSelectIacImportKind,
    handleApproveIacImport,
    closeIacImportPreview,
    handleExport,
    handleExportBundle
  };
}
