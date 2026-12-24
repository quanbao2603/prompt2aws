/**
 * Active document list, current page, serialized CAS write queue, and layout state (`S4-4`).
 */

import { useCallback, useEffect, useRef, useState, type SetStateAction } from "react";

import type { DocumentReadApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  LayoutResult,
  WorkbenchTab
} from "../../api/types";
import {
  isExampleDocument,
  isExampleDocumentId,
  readPageIdFromHash,
  type DeepLinkLocation
} from "../../canvas/docHelpers";
import type {
  SyncLocationOptions,
  WorkspaceSessionEvent,
  WorkspaceSessionListener
} from "./useWorkspaceSession";

const INTERNAL_SSE_MUTATIONS = new Set([
  "connected",
  "mcp_proposals_changed",
  "mcp_proposal_decided",
  "external_workspace_changed",
  "layout_updated",
  "topology_updated",
  "document_undone",
  "document_redone",
  "version_restored"
]);

export interface LatestDocSnapshot {
  docId: string;
  revision: number;
  topoFp: string;
  fullFp: string;
  pageId: string;
  doc: ArchitectureDocument | null;
  layout: LayoutResult | null;
}

export interface CommitDocOptions {
  selectDoc?: boolean;
  pageId?: string;
  fit?: boolean;
  clearSelection?: boolean;
  summary?: DocumentSummary | null;
  pushHistory?: boolean;
  skipUrlSync?: boolean;
}

export type CommitDocFn = (
  docId: string,
  doc: ArchitectureDocument,
  rev: number,
  nextTopoFp: string,
  nextFullFp: string,
  nextLayout: LayoutResult | null,
  opts?: CommitDocOptions
) => void;

export type ActiveDocumentApiPort = Pick<
  DocumentReadApiPort,
  "listDocuments" | "getLayout" | "resetSample"
>;

export interface UseActiveDocumentStateOptions {
  api: ActiveDocumentApiPort;
  session: {
    showInfo: (msg: string) => void;
    showError: (err: unknown) => void;
    syncLocationHash: (docId: string, pageId?: string, opts?: SyncLocationOptions) => void;
    readAndSyncDeepLink: () => DeepLinkLocation;
    subscribeSessionEvents: (listener: WorkspaceSessionListener) => () => void;
    emitSessionEvent: (event: WorkspaceSessionEvent) => void;
  };
  history: {
    refreshVersions: (docId: string) => Promise<unknown>;
    clearHistoryState: () => void;
  };
  onClearSelection: () => void;
  setBusy: (busy: boolean) => void;
  triggerFit: () => void;
}

export function useActiveDocumentState({
  api,
  session,
  history,
  onClearSelection,
  setBusy,
  triggerFit
}: UseActiveDocumentStateOptions) {
  const [documents, setDocuments] = useState<DocumentSummary[]>([]);
  const [activeDocId, setActiveDocId] = useState("");
  const [activePageId, setActivePageId] = useState("page_main");
  const [activeDoc, setActiveDoc] = useState<ArchitectureDocument | null>(null);
  const [layout, setLayout] = useState<LayoutResult | null>(null);
  const [revision, setRevision] = useState(0);
  const [topoFp, setTopoFp] = useState("");

  const latestDocRef = useRef<LatestDocSnapshot>({
    docId: "",
    revision: 0,
    topoFp: "",
    fullFp: "",
    pageId: "page_main",
    doc: null,
    layout: null
  });
  const writeQueueRef = useRef<Promise<void>>(Promise.resolve());

  const { showInfo, showError, syncLocationHash, readAndSyncDeepLink, subscribeSessionEvents, emitSessionEvent } =
    session;
  const { refreshVersions, clearHistoryState } = history;

  const syncLatestDocState = useCallback(
    (
      docId: string,
      doc: ArchitectureDocument | null,
      rev: number,
      nextTopoFp: string,
      nextFullFp: string,
      nextLayout: LayoutResult | null,
      explicitPageId?: string
    ) => {
      const resolvedLayout = doc === null ? null : nextLayout ?? latestDocRef.current.layout;
      const fallback = doc?.pages?.[0]?.id ?? "page_main";
      const resolvedPageId =
        explicitPageId ??
        resolvedLayout?.page_id ??
        (doc?.pages?.some((p) => p.id === latestDocRef.current.pageId)
          ? latestDocRef.current.pageId
          : fallback);
      latestDocRef.current = {
        docId,
        revision: rev,
        topoFp: nextTopoFp,
        fullFp: nextFullFp,
        pageId: resolvedPageId,
        doc,
        layout: resolvedLayout
      };
      return resolvedPageId;
    },
    []
  );

  const commitDocState = useCallback<CommitDocFn>(
    (docId, doc, rev, nextTopoFp, nextFullFp, nextLayout, opts) => {
      const pid = syncLatestDocState(docId, doc, rev, nextTopoFp, nextFullFp, nextLayout, opts?.pageId);
      if (opts?.selectDoc) setActiveDocId(docId);
      setActivePageId(pid);
      if ((opts?.selectDoc || opts?.pageId) && !opts?.skipUrlSync) {
        const first = doc.pages[0]?.id;
        syncLocationHash(docId, first && pid !== first ? pid : undefined, {
          push: opts?.pushHistory
        });
      }
      setActiveDoc(doc);
      setRevision(rev);
      setTopoFp(nextTopoFp);
      setLayout(nextLayout);
      setDocuments((prev) =>
        prev.map((d) =>
          d.id === docId
            ? opts?.summary ?? { ...d, document_revision: rev, title: doc.meta.title, page_count: doc.pages.length }
            : d
        )
      );
      if (opts?.clearSelection) onClearSelection();
      if (opts?.fit) triggerFit();
    },
    [syncLatestDocState, syncLocationHash, onClearSelection, triggerFit]
  );

  const refreshDocLists = useCallback(
    async (docId: string) => {
      const [docs] = await Promise.all([api.listDocuments(), refreshVersions(docId)]);
      setDocuments(docs);
    },
    [api, refreshVersions]
  );

  const enqueueWrite = useCallback((task: () => Promise<void>) => {
    writeQueueRef.current = writeQueueRef.current.then(task, task);
    return writeQueueRef.current;
  }, []);

  const clearDocState = useCallback(
    (opts?: { home?: boolean; tab?: WorkbenchTab; pushHistory?: boolean; skipUrlSync?: boolean }) => {
      syncLatestDocState("", null, 0, "", "", null);
      setActiveDocId("");
      setActivePageId("page_main");
      setActiveDoc(null);
      setRevision(0);
      setTopoFp("");
      setLayout(null);
      clearHistoryState();
      if (!opts?.skipUrlSync) {
        syncLocationHash("", undefined, {
          home: opts?.home,
          tab: opts?.tab,
          push: opts?.pushHistory
        });
      }
    },
    [syncLatestDocState, clearHistoryState, syncLocationHash]
  );

  const loadDocument = useCallback(
    async (
      docId: string,
      opts?: {
        autoResetExample?: boolean;
        pageId?: string;
        home?: boolean;
        tab?: WorkbenchTab;
        pushHistory?: boolean;
        skipUrlSync?: boolean;
      }
    ) => {
      emitSessionEvent({ type: "doc_loading" });
      if (!docId) {
        clearDocState({
          home: opts?.home,
          tab: opts?.tab,
          pushHistory: opts?.pushHistory,
          skipUrlSync: opts?.skipUrlSync
        });
        onClearSelection();
        return;
      }
      const requestedPageId =
        opts?.pageId ??
        (docId === latestDocRef.current.docId ? latestDocRef.current.pageId : readPageIdFromHash()) ??
        "";
      let layoutRes;
      try {
        layoutRes = await api.getLayout(docId, requestedPageId || undefined);
      } catch (err) {
        if (!requestedPageId) throw err;
        layoutRes = await api.getLayout(docId);
      }
      if (opts?.autoResetExample && isExampleDocument(layoutRes.document)) {
        const { execResetExample } = await import("../actions/documentMutationActions");
        await execResetExample({ api, commitDocState, refreshDocLists, showInfo }, docId);
        return;
      }
      await refreshVersions(docId);
      const nextLayout =
        (requestedPageId ? layoutRes.layouts.find((l) => l.page_id === requestedPageId) : undefined) ??
        layoutRes.layouts[0] ??
        null;
      const resolvedPageId = nextLayout?.page_id ?? layoutRes.document.pages[0]?.id ?? "page_main";
      commitDocState(
        docId,
        layoutRes.document,
        layoutRes.document_revision,
        layoutRes.topology_fingerprint || nextLayout?.topology_fingerprint || "",
        layoutRes.full_fingerprint || nextLayout?.full_fingerprint || "",
        nextLayout,
        {
          selectDoc: true,
          pageId: resolvedPageId,
          clearSelection: true,
          fit: true,
          pushHistory: opts?.pushHistory,
          skipUrlSync: opts?.skipUrlSync
        }
      );
    },
    [api, clearDocState, commitDocState, emitSessionEvent, onClearSelection, refreshDocLists, refreshVersions, showInfo]
  );

  const handleSwitchPage = useCallback(
    async (pageId: string, opts?: { pushHistory?: boolean; skipUrlSync?: boolean }) => {
      const curDocId = latestDocRef.current.docId;
      if (!curDocId || !pageId || pageId === latestDocRef.current.pageId) return;
      const { execSwitchPage } = await import("../actions/documentMutationActions");
      await execSwitchPage({
        api,
        curDocId,
        pageId,
        onClearSelection,
        commitDocState,
        setBusy,
        showError,
        pushHistory: opts?.pushHistory ?? true,
        skipUrlSync: opts?.skipUrlSync
      });
    },
    [api, onClearSelection, commitDocState, setBusy, showError]
  );

  const refreshDocuments = useCallback(
    async (preferredDocId?: string, opts?: { autoResetExample?: boolean }) => {
      const deepLink = readAndSyncDeepLink();
      const docs = await api.listDocuments();
      setDocuments(docs);
      const curId = latestDocRef.current.docId;
      const stayEmpty =
        !preferredDocId &&
        !curId &&
        (deepLink.home || (!deepLink.docId && deepLink.tab !== "canvas"));
      const targetId = stayEmpty
        ? ""
        : (preferredDocId ??
          (curId && docs.some((d) => d.id === curId)
            ? curId
            : deepLink.docId && docs.some((d) => d.id === deepLink.docId)
              ? deepLink.docId
              : docs.find((d) => !isExampleDocumentId(d.id))?.id ?? ""));
      if (targetId) {
        await loadDocument(targetId, {
          autoResetExample: opts?.autoResetExample,
          pageId: targetId === deepLink.docId && deepLink.pageId ? deepLink.pageId : undefined,
          pushHistory: false
        });
      } else {
        clearDocState({ home: deepLink.home, tab: deepLink.tab, pushHistory: false });
      }
    },
    [api, clearDocState, loadDocument, readAndSyncDeepLink]
  );

  useEffect(() => {
    return subscribeSessionEvents((ev) => {
      if (ev.type === "hash_change") {
        const cur = latestDocRef.current;
        if (ev.link.docId && ev.link.docId !== cur.docId) {
          void loadDocument(ev.link.docId, {
            pageId: ev.link.pageId || undefined,
            pushHistory: false,
            skipUrlSync: true
          }).catch(() => undefined);
        } else if (!ev.link.docId && cur.docId) {
          clearDocState({ home: ev.link.home, tab: ev.link.tab, skipUrlSync: true });
          onClearSelection();
        } else if (
          ev.link.pageId &&
          ev.link.pageId !== cur.pageId &&
          cur.doc?.pages.some((p) => p.id === ev.link.pageId)
        ) {
          void handleSwitchPage(ev.link.pageId, { skipUrlSync: true });
        } else if (
          !ev.link.pageId &&
          cur.doc?.pages[0] &&
          cur.pageId !== cur.doc.pages[0].id
        ) {
          void handleSwitchPage(cur.doc.pages[0].id, { skipUrlSync: true });
        }
      } else if (ev.type === "sse" && !INTERNAL_SSE_MUTATIONS.has(ev.envelope.event)) {
        void api.listDocuments().then((docs) => setDocuments(docs as SetStateAction<DocumentSummary[]>)).catch(() => undefined);
      }
    });
  }, [api, subscribeSessionEvents, loadDocument, clearDocState, onClearSelection, handleSwitchPage]);

  return {
    documents,
    setDocuments,
    activeDocId,
    activePageId,
    activeDoc,
    layout,
    revision,
    topoFp,
    latestDocRef,
    enqueueWrite,
    commitDocState,
    loadDocument,
    refreshDocLists,
    refreshDocuments,
    handleSwitchPage
  };
}
