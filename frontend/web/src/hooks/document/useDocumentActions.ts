/**
 * Workspace document actions: sample creation, rename, page management,
 * discovery approval, and lifecycle delegation (`S4-4` narrow options).
 */

import { useCallback, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import type {
  ArchitectureDocument,
  DocumentSummary,
  ResolvedTheme,
  SampleId,
  VersionSummary,
  WorkbenchTab
} from "../../api/types";
import { isExampleDocumentId } from "../../canvas/docHelpers";
import type { DocMutationCtx, DocumentActionsApiPort } from "../actions/documentMutationActions";
import type { CommitDocFn, LatestDocSnapshot } from "./useActiveDocumentState";
import type { CaptureConflictFn, ConflictSource } from "../ai/useConflictRecovery";
import { useDocumentLifecycleActions } from "./useDocumentLifecycleActions";

export type { DocumentActionsApiPort };

export interface DocumentActionsDocSlice {
  activeDocId: string;
  documents: DocumentSummary[];
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  commitDocState: CommitDocFn;
  setDocuments: Dispatch<SetStateAction<DocumentSummary[]>>;
  loadDocument: (docId: string) => Promise<void>;
  refreshDocLists: (docId: string) => Promise<void>;
}

export interface DocumentActionsCallbacks {
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}

export interface UseDocumentActionsOptions {
  api: DocumentActionsApiPort;
  resolvedTheme: ResolvedTheme;
  docState: DocumentActionsDocSlice;
  setVersions: Dispatch<SetStateAction<VersionSummary[]>>;
  callbacks: DocumentActionsCallbacks;
}

const loadDocActions = () => import("../actions/documentMutationActions");

export function useDocumentActions({
  api,
  resolvedTheme,
  docState,
  setVersions,
  callbacks
}: UseDocumentActionsOptions) {
  const { activeDocId, documents, latestDocRef, enqueueWrite, commitDocState, setDocuments, loadDocument, refreshDocLists } = docState;
  const { refreshAll, onSwitchTab, setBusy, showInfo, showError, onRevisionConflict } = callbacks;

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
    api, activeDocId, documents, latestDocRef, commitDocState,
    setDocuments, setVersions, loadDocument, refreshDocLists, refreshAll,
    onSwitchTab, isExampleId: isExampleDocumentId, showInfo
  }), [
    api, activeDocId, documents, latestDocRef, commitDocState,
    setDocuments, setVersions, loadDocument, refreshDocLists, refreshAll,
    onSwitchTab, showInfo
  ]);

  const handleCreateSample = useCallback(
    (sampleId: SampleId, customTitle?: string) => runBusy(async () => (await loadDocActions()).execCreateSample(getCtx(), sampleId, customTitle)),
    [getCtx, runBusy]
  );

  const lifecycle = useDocumentLifecycleActions({
    api, resolvedTheme, activeDocId, documents, enqueueWrite, getCtx, refreshAll, onSwitchTab, runBusy, showInfo
  });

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
    (fn: (ctx: DocMutationCtx) => Promise<void>, allowBlankInit = false) =>
      enqueueWrite(() => {
        const cur = latestDocRef.current;
        if (!cur.docId && !allowBlankInit) return Promise.resolve();
        return runBusy(() => fn(getCtx()), () => {
          const latest = latestDocRef.current;
          return { source: "page_mutation", docId: latest.docId, expectedRevision: latest.revision };
        });
      }),
    [enqueueWrite, getCtx, latestDocRef, runBusy]
  );

  const act = useCallback(
    <A extends unknown[]>(
      run: (m: typeof import("../actions/documentMutationActions"), ctx: DocMutationCtx, ...args: A) => Promise<void>,
      allowBlankInit = false
    ) =>
      (...args: A) => runPageOp(async (ctx) => run(await loadDocActions(), ctx, ...args), allowBlankInit),
    [runPageOp]
  );

  const handleAddPage = useCallback((name: string, direction?: string) => {
    const t = name.trim();
    return t ? act((m, ctx) => m.execAddPage(ctx, t, direction), true)() : Promise.resolve();
  }, [act]);
  const handleRenamePage = useCallback((pageId: string, name: string) => {
    const t = name.trim();
    return t ? act((m, ctx) => m.execRenamePage(ctx, pageId, t), true)() : Promise.resolve();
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
        () => ({ source: "page_mutation", docId: doc.meta.id, expectedRevision: documents.find((d) => d.id === doc.meta.id)?.document_revision })
      );
      return ok;
    },
    [api, documents, refreshAll, onSwitchTab, runBusy, showInfo]
  );

  return {
    handleCreateSample, handleRenameDocument, handleApproveDiscoveredDoc,
    handleAddPage, handleRenamePage, handleDeletePage, ...lifecycle
  };
}
