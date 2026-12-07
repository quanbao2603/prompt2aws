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

export function useDocumentActions(opts: UseDocumentActionsOptions) {
  const {
    api,
    resolvedTheme,
    activeDocId,
    documents,
    latestDocRef,
    enqueueWrite,
    syncLatestDocState,
    commitDocState,
    setDocuments,
    setVersions,
    setRedoStack,
    setActiveDoc,
    setRevision,
    setTopoFp,
    setCatalogMode,
    setCatalogRevision,
    loadDocument,
    refreshDocLists,
    refreshAll,
    onSwitchTab,
    setBusy,
    showInfo,
    showError,
    onRevisionConflict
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
        if (!ctx || !onRevisionConflict?.(err, ctx)) {
          showError(err);
        }
      } finally {
        setBusy(false);
      }
    },
    [setBusy, onRevisionConflict, showError]
  );

  const handleSyncCatalog = useCallback(async () => {
    try {
      const res = await api.syncCatalog();
      setCatalogMode(res.sync.asset_mode);
      setCatalogRevision((r) => r + 1);
      await refreshAll();
      showInfo(
        `Synced official AWS Architecture Icons (${res.sync.total_icons} icons, release ${res.sync.release_date ?? "latest"}).`
      );
    } catch (err) {
      showError(err);
    }
  }, [api, setCatalogMode, setCatalogRevision, refreshAll, showError, showInfo]);

  const handleCreateSample = useCallback(
    (sampleId: SampleId, customTitle?: string) =>
      runBusy(async () => {
        let resolvedTitle = customTitle?.trim() || undefined;
        if (sampleId === "blank" && !resolvedTitle) {
          const existingTitles = new Set(documents.map((d) => d.title.trim().toLowerCase()));
          if (!existingTitles.has("my aws architecture")) {
            resolvedTitle = "My AWS Architecture";
          } else {
            let idx = 2;
            while (existingTitles.has(`my aws architecture ${idx}`)) idx += 1;
            resolvedTitle = `My AWS Architecture ${idx}`;
          }
        }
        const res = resolvedTitle
          ? await api.createFromSample(sampleId, { title: resolvedTitle })
          : await api.createFromSample(sampleId);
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
        showInfo(
          sampleId === "blank"
            ? `Created blank project "${res.summary.title}" — all edits are saved across reload.`
            : `Loaded AWS example "${res.summary.title}" (auto-resets on reload; click Save Copy to keep edits).`
        );
      }),
    [api, documents, commitDocState, onSwitchTab, refreshDocLists, runBusy, showInfo]
  );

  const lifecycle = useDocumentLifecycleActions({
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
    isExampleId: isExampleDocumentId,
    runBusy,
    showInfo
  });

  const handleRenameDocument = useCallback(
    (docId: string, nextTitle: string) => {
      const trimmed = nextTitle.trim();
      if (!docId || !trimmed) return;
      return enqueueWrite(() =>
        runBusy(
          async () => {
            const cur = latestDocRef.current;
            const isCurrent = cur.docId === docId && cur.doc !== null;
            const sourceDoc = isCurrent && cur.doc ? cur.doc : await api.getDocument(docId);
            if (sourceDoc.meta.title.trim() === trimmed) return;
            const expectedRev = isCurrent ? cur.revision : sourceDoc.document_revision;
            const updatedDoc: ArchitectureDocument = {
              ...sourceDoc,
              document_revision: expectedRev + 1,
              meta: { ...sourceDoc.meta, title: trimmed }
            };
            const saved = await api.saveDocument(
              updatedDoc,
              expectedRev,
              `Renamed canvas to "${trimmed}"`
            );
            setDocuments((prev) =>
              prev.map((d) => (d.id === saved.document.id ? saved.document : d))
            );
            if (isCurrent) {
              const committedDoc = { ...updatedDoc, document_revision: saved.document.document_revision };
              syncLatestDocState(
                docId,
                committedDoc,
                saved.document.document_revision,
                saved.document.topology_fingerprint,
                saved.document.full_fingerprint,
                null
              );
              setRedoStack([]);
              setActiveDoc(committedDoc);
              setRevision(saved.document.document_revision);
              setTopoFp(saved.document.topology_fingerprint);
              setVersions(await api.listVersions(docId));
            }
            showInfo(`Renamed canvas to "${saved.document.title}".`);
          },
          () => ({
            source: "page_mutation",
            docId,
            expectedRevision: latestDocRef.current.docId === docId ? latestDocRef.current.revision : undefined
          })
        )
      );
    },
    [
      api,
      enqueueWrite,
      latestDocRef,
      syncLatestDocState,
      setDocuments,
      setRedoStack,
      setActiveDoc,
      setRevision,
      setTopoFp,
      setVersions,
      runBusy,
      showInfo
    ]
  );

  const handleAddPage = useCallback(
    (name: string, direction?: string) =>
      enqueueWrite(() => {
        const cur = latestDocRef.current;
        if (!cur.docId || !name.trim()) return Promise.resolve();
        return runBusy(
          async () => {
            const res = await api.addPage(cur.docId, cur.revision, name.trim(), direction);
            const nextLayout = res.layouts.find((l) => l.page_id === res.page_id) ?? res.layouts[0] ?? null;
            commitDocState(
              cur.docId,
              res.document,
              res.document_revision,
              res.topology_fingerprint,
              res.full_fingerprint,
              nextLayout,
              { pageId: res.page_id, clearSelection: true, fit: true }
            );
            await refreshDocLists(cur.docId);
            showInfo(`Added page "${name.trim()}".`);
          },
          () => ({ source: "page_mutation", docId: cur.docId, expectedRevision: cur.revision })
        );
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, runBusy, showInfo]
  );

  const handleRenamePage = useCallback(
    (pageId: string, name: string) =>
      enqueueWrite(() => {
        const cur = latestDocRef.current;
        if (!cur.docId || !name.trim()) return Promise.resolve();
        return runBusy(
          async () => {
            const res = await api.renamePage(cur.docId, pageId, cur.revision, name.trim());
            const keepId = cur.pageId || pageId;
            const nextLayout = res.layouts.find((l) => l.page_id === keepId) ?? res.layouts[0] ?? null;
            commitDocState(
              cur.docId,
              res.document,
              res.document_revision,
              res.topology_fingerprint,
              res.full_fingerprint,
              nextLayout,
              { pageId: keepId }
            );
            await refreshDocLists(cur.docId);
            showInfo(`Renamed page to "${name.trim()}".`);
          },
          () => ({ source: "page_mutation", docId: cur.docId, expectedRevision: cur.revision })
        );
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, runBusy, showInfo]
  );

  const handleDeletePage = useCallback(
    (pageId: string, approved: boolean) =>
      enqueueWrite(() => {
        const cur = latestDocRef.current;
        if (!cur.docId) return Promise.resolve();
        return runBusy(
          async () => {
            const res = await api.deletePage(cur.docId, pageId, cur.revision, approved);
            const nextPageId =
              cur.pageId === pageId
                ? res.document.pages[0]?.id ?? "page_main"
                : cur.pageId || res.document.pages[0]?.id || "page_main";
            const nextLayout = res.layouts.find((l) => l.page_id === nextPageId) ?? res.layouts[0] ?? null;
            commitDocState(
              cur.docId,
              res.document,
              res.document_revision,
              res.topology_fingerprint,
              res.full_fingerprint,
              nextLayout,
              { pageId: nextPageId, clearSelection: cur.pageId === pageId, fit: cur.pageId === pageId }
            );
            await refreshDocLists(cur.docId);
            showInfo("Deleted page.");
          },
          () => ({ source: "page_mutation", docId: cur.docId, expectedRevision: cur.revision })
        );
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, runBusy, showInfo]
  );

  const handleApproveDiscoveredDoc = useCallback(
    async (doc: ArchitectureDocument): Promise<boolean> => {
      let ok = false;
      await runBusy(
        async () => {
          const existing = documents.find((d) => d.id === doc.meta.id);
          const saved = await api.saveDocument(
            doc,
            existing ? existing.document_revision : null,
            "Approved AWS discovery preview"
          );
          await refreshAll(saved.document.id);
          onSwitchTab("canvas");
          showInfo(
            `Saved discovered architecture "${saved.document.title}" (rev ${saved.document.document_revision}).`
          );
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
    handleSyncCatalog,
    handleCreateSample,
    handleRenameDocument,
    handleApproveDiscoveredDoc,
    handleAddPage,
    handleRenamePage,
    handleDeletePage,
    ...lifecycle
  };
}
