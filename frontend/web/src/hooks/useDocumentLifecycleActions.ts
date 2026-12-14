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
  ExportThemePreset,
  LayoutResult,
  ResolvedTheme,
  WorkbenchTab
} from "../api/types";
import type { IacImportPreviewState } from "../components/IacImportPreviewModal";
import type { DocMutationCtx } from "./documentMutationActions";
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
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  runBusy: RunBusyFn;
  showInfo: (msg: string) => void;
  getCtx?: () => DocMutationCtx;
  latestDocRef?: MutableRefObject<LatestDocSnapshot>;
  commitDocState?: (docId: string, doc: ArchitectureDocument, rev: number, topoFp: string, fullFp: string, nextLayout: LayoutResult | null, opts?: CommitDocOptions) => void;
  setDocuments?: Dispatch<SetStateAction<DocumentSummary[]>>;
  loadDocument?: (docId: string) => Promise<void>;
  refreshDocLists?: (docId: string) => Promise<void>;
  isExampleId?: (id: string) => boolean;
}

const loadDocActions = () => import("./documentMutationActions");
const loadIacWorkflow = () => import("../canvas/iacImportWorkflow");

export function useDocumentLifecycleActions(opts: UseDocumentLifecycleActionsOptions) {
  const { api, resolvedTheme, activeDocId, documents, enqueueWrite, refreshAll, onSwitchTab, runBusy, showInfo } = opts;
  const [iacImportPreview, setIacImportPreview] = useState<IacImportPreviewState | null>(null);
  const getCtx = useCallback((): DocMutationCtx => opts.getCtx?.() ?? (opts as unknown as DocMutationCtx), [opts]);

  const handleDuplicateDocument = useCallback(
    (docId: string, title?: string) =>
      docId ? runBusy(async () => (await loadDocActions()).execDuplicateDocument(getCtx(), docId, title)) : Promise.resolve(),
    [getCtx, runBusy]
  );
  const handleSaveCopy = useCallback(() => handleDuplicateDocument(activeDocId), [handleDuplicateDocument, activeDocId]);

  const handleDeleteDocument = useCallback(
    (docId: string, expectedRevision: number) =>
      docId ? enqueueWrite(() => runBusy(
        async () => (await loadDocActions()).execDeleteDocument(getCtx(), docId, expectedRevision),
        () => ({ source: "page_mutation", docId, expectedRevision })
      )) : Promise.resolve(),
    [enqueueWrite, getCtx, runBusy]
  );

  const runIac = useCallback(
    (fn: (m: typeof import("../canvas/iacImportWorkflow"), deps: { api: LocalCanvasApiPort; documents: DocumentSummary[]; refreshAll: (id?: string) => Promise<void>; onSwitchTab: (tab: WorkbenchTab) => void; showInfo: (msg: string) => void; setIacImportPreview: Dispatch<SetStateAction<IacImportPreviewState | null>> }) => Promise<void>) =>
      runBusy(async () => fn(await loadIacWorkflow(), { api, documents, refreshAll, onSwitchTab, showInfo, setIacImportPreview })),
    [api, documents, refreshAll, onSwitchTab, runBusy, showInfo]
  );

  const handleFileImport = useCallback((file: File) => runIac((m, d) => m.runFileImportWorkflow(file, d)), [runIac]);
  const handleSelectIacImportKind = useCallback(
    (kind: string) => iacImportPreview ? runIac((m, d) => m.selectIacImportKindWorkflow(iacImportPreview, kind, d)) : Promise.resolve(),
    [runIac, iacImportPreview]
  );
  const handleApproveIacImport = useCallback(
    () => iacImportPreview?.response ? runIac((m, d) => m.approveIacImportWorkflow(iacImportPreview, d)) : Promise.resolve(),
    [runIac, iacImportPreview]
  );
  const closeIacImportPreview = useCallback(() => setIacImportPreview(null), []);

  const runExport = useCallback(
    (fn: (m: typeof import("../api/artifactDownload")) => Promise<string>) =>
      activeDocId ? runBusy(async () => showInfo(await fn(await import("../api/artifactDownload")))) : Promise.resolve(),
    [activeDocId, runBusy, showInfo]
  );
  const pageId = () => getCtx().latestDocRef.current.pageId;
  const handleExport = useCallback(
    (format: ExportFormat, scale = 1.0, filenameExt?: string, themeOverride?: ExportThemePreset) =>
      runExport((m) => m.execExportArtifact(api, activeDocId, format, resolvedTheme, scale, pageId(), filenameExt, themeOverride)),
    [api, activeDocId, getCtx, resolvedTheme, runExport]
  );
  const handleExportBundle = useCallback(
    (format: ExportBundleFormat, scale = 1.0, themeOverride?: ExportThemePreset) =>
      runExport((m) => m.execExportBundle(api, activeDocId, format, resolvedTheme, scale, themeOverride)),
    [api, activeDocId, resolvedTheme, runExport]
  );
  const handleCopyExport = useCallback(
    (format: "svg" | "png" | "mermaid", themeOverride?: ExportThemePreset) =>
      runExport((m) => m.execCopyArtifact(api, activeDocId, format, resolvedTheme, pageId(), themeOverride)),
    [api, activeDocId, getCtx, resolvedTheme, runExport]
  );

  return {
    iacImportPreview, handleDuplicateDocument, handleSaveCopy, handleDeleteDocument,
    handleFileImport, handleSelectIacImportKind, handleApproveIacImport,
    closeIacImportPreview, handleExport, handleExportBundle, handleCopyExport
  };
}
