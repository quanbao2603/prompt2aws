/**
 * Workspace document actions: sample creation, rename, page management,
 * catalog sync, discovery approval, and lifecycle delegation.
 */

import { useCallback, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  LayoutResult,
  ResolvedTheme,
  SampleId,
  VersionSummary,
  WorkbenchTab
} from "../api/types";
import { isExampleDocumentId } from "../canvas/docHelpers";
import type { DocMutationCtx } from "./documentMutationActions";
import type { CaptureConflictFn, ConflictSource } from "./useConflictRecovery";
import { useDocumentLifecycleActions } from "./useDocumentLifecycleActions";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export {
  buildIconAssetIndex,
  isExampleDocument,
  isExampleDocumentId,
  readDocIdFromHash,
  readPageIdFromHash,
  writeDocIdToHash
} from "../canvas/docHelpers";

export interface UseDocumentActionsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  activeDocId: string;
  documents: DocumentSummary[];
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  syncLatestDocState: (
    docId: string,
    doc: ArchitectureDocument | null,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null
  ) => void;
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
  setVersions: Dispatch<SetStateAction<VersionSummary[]>>;
  setRedoStack: Dispatch<SetStateAction<string[]>>;
  setActiveDoc: Dispatch<SetStateAction<ArchitectureDocument | null>>;
  setRevision: Dispatch<SetStateAction<number>>;
  setTopoFp: Dispatch<SetStateAction<string>>;
  setCatalogMode: Dispatch<SetStateAction<string>>;
  setCatalogRevision: Dispatch<SetStateAction<number>>;
  loadDocument: (docId: string) => Promise<void>;
  refreshDocLists: (docId: string) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}

const loadDocActions = () => import("./documentMutationActions");

export function useDocumentActions(opts: UseDocumentActionsOptions) {
  const {
    api, resolvedTheme, activeDocId, documents, latestDocRef, enqueueWrite,
    syncLatestDocState, commitDocState, setDocuments, setVersions, setRedoStack,
    setActiveDoc, setRevision, setTopoFp, setCatalogMode, setCatalogRevision,
    loadDocument, refreshDocLists, refreshAll, onSwitchTab, setBusy, showInfo,
    showError, onRevisionConflict
  } = opts;

  const runBusy = useCallback(
    async (
      fn: () => Promise<void>,
      getConflictCtx?: () => { source: ConflictSource; docId: string; expectedRevision?: number }
    ) => {
      setBusy(true);
      try {
        await fn();
      } catch (err) {
        const ctx = getConflictCtx?.();
        if (!ctx || !onRevisionConflict?.(err, ctx)) showError(err);
      } finally {
        setBusy(false);
      }
    },
    [setBusy, onRevisionConflict, showError]
  );

  const getCtx = useCallback((): DocMutationCtx => ({
    api, activeDocId, documents, latestDocRef, syncLatestDocState, commitDocState,
    setDocuments, setVersions, setRedoStack, setActiveDoc, setRevision, setTopoFp,
    loadDocument, refreshDocLists, refreshAll, onSwitchTab,
    isExampleId: isExampleDocumentId, showInfo
  }), [
    api, activeDocId, documents, latestDocRef, syncLatestDocState, commitDocState,
    setDocuments, setVersions, setRedoStack, setActiveDoc, setRevision, setTopoFp,
    loadDocument, refreshDocLists, refreshAll, onSwitchTab, showInfo
  ]);

  const handleSyncCatalog = useCallback(async () => {
    try { await (await loadDocActions()).execSyncCatalog(api, setCatalogMode, setCatalogRevision, refreshAll, showInfo); }
    catch (err) { showError(err); }
  }, [api, setCatalogMode, setCatalogRevision, refreshAll, showError, showInfo]);

  const handleCreateSample = useCallback(
    (sampleId: SampleId, customTitle?: string) => runBusy(async () => (await loadDocActions()).execCreateSample(getCtx(), sampleId, customTitle)),
    [getCtx, runBusy]
  );

  const lifecycle = useDocumentLifecycleActions({ api, resolvedTheme, activeDocId, documents, enqueueWrite, getCtx, refreshAll, onSwitchTab, runBusy, showInfo });

  const handleRenameDocument = useCallback(
    (docId: string, nextTitle: string) => {
      const t = nextTitle.trim();
      if (!docId || !t) return;
      return enqueueWrite(() => runBusy(
        async () => (await loadDocActions()).execRenameDocument(getCtx(), docId, t),
        () => ({ source: "page_mutation", docId, expectedRevision: latestDocRef.current.docId === docId ? latestDocRef.current.revision : undefined })
      ));
    },
    [enqueueWrite, getCtx, latestDocRef, runBusy]
  );

  const runPageOp = useCallback(
    (fn: (ctx: DocMutationCtx) => Promise<void>) =>
      enqueueWrite(() => {
        const cur = latestDocRef.current;
        if (!cur.docId) return Promise.resolve();
        return runBusy(() => fn(getCtx()), () => ({ source: "page_mutation", docId: cur.docId, expectedRevision: cur.revision }));
      }),
    [enqueueWrite, getCtx, latestDocRef, runBusy]
  );

  const act = useCallback(
    <A extends unknown[]>(run: (m: typeof import("./documentMutationActions"), ctx: DocMutationCtx, ...args: A) => Promise<void>) =>
      (...args: A) => runPageOp(async (ctx) => run(await loadDocActions(), ctx, ...args)),
    [runPageOp]
  );

  const handleAddPage = useCallback((name: string, direction?: string) => {
    const t = name.trim();
    return t ? act((m, ctx) => m.execAddPage(ctx, t, direction))() : Promise.resolve();
  }, [act]);
  const handleRenamePage = useCallback((pageId: string, name: string) => {
    const t = name.trim();
    return t ? act((m, ctx) => m.execRenamePage(ctx, pageId, t))() : Promise.resolve();
  }, [act]);
  const handleDeletePage = useCallback(
    (pageId: string, approved: boolean) => act((m, ctx) => m.execDeletePage(ctx, pageId, approved))(),
    [act]
  );

  const handleApproveDiscoveredDoc = useCallback(
    async (doc: ArchitectureDocument): Promise<boolean> => {
      let ok = false;
      await runBusy(
        async () => {
          await (await loadDocActions()).execApproveDiscoveredDoc(api, doc, documents, refreshAll, onSwitchTab, showInfo);
          ok = true;
        },
        () => ({
          source: "page_mutation",
          docId: doc.meta.id,
          expectedRevision: documents.find((d) => d.id === doc.meta.id)?.document_revision
        })
      );
      return ok;
    },
    [api, documents, refreshAll, onSwitchTab, runBusy, showInfo]
  );

  return {
    handleSyncCatalog, handleCreateSample, handleRenameDocument, handleApproveDiscoveredDoc,
    handleAddPage, handleRenamePage, handleDeletePage, ...lifecycle
  };
}
