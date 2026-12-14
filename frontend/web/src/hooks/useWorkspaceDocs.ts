/**
 * Workspace document state, bootstrap hydration, CAS serial write queue, SSE sync,
 * deep-link/hashchange coordination, and live online/offline listeners (`W-P0-1`, `W-P0-3`, `W-P0-6`).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type {
  AiDeltaEvent,
  AiProgressEvent,
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  DocumentSummary,
  HealthCapabilities,
  HistoryCursorDto,
  LayoutResult,
  NetworkState,
  ResolvedTheme,
  SseEnvelope,
  VersionSummary,
  WorkbenchTab
} from "../api/types";
import type { CaptureConflictFn } from "./useConflictRecovery";
import {
  buildIconAssetIndex,
  isExampleDocument,
  isExampleDocumentId,
  readDeepLinkFromLocation,
  readPageIdFromHash,
  readProposalIdFromHash,
  useDocumentActions,
  writeDocIdToHash
} from "./useDocumentActions";
import { useToastQueue } from "./useToastQueue";

export { isExampleDocument, isExampleDocumentId };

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
}

export interface WorkspaceBannerState {
  kind: "info" | "error";
  text: string;
  code?: string;
}

export interface UseWorkspaceDocsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  onAiProgressEvent: (event: AiProgressEvent) => void;
  onAiDeltaEvent?: (event: AiDeltaEvent) => void;
  onSseEvent?: (event: SseEnvelope) => void;
  onSseStatusChange?: (connected: boolean) => void;
  onClearProposal: () => void;
  onClearSelection: () => void;
  onSwitchTab: (tab: WorkbenchTab) => void;
  onRevisionConflict?: CaptureConflictFn;
}

function extractErrorCode(err: unknown): string | undefined {
  if (err && typeof err === "object" && "code" in err && typeof (err as { code?: unknown }).code === "string") {
    return (err as { code: string }).code;
  }
  return undefined;
}

export function useWorkspaceDocs({
  api,
  resolvedTheme,
  onAiProgressEvent,
  onAiDeltaEvent,
  onSseEvent,
  onSseStatusChange,
  onClearProposal,
  onClearSelection,
  onSwitchTab,
  onRevisionConflict
}: UseWorkspaceDocsOptions) {
  const [networkState, setNetworkState] = useState<NetworkState>("local-only");
  const [catalogMode, setCatalogMode] = useState("metadata-only");
  const [capabilities, setCapabilities] = useState<HealthCapabilities | undefined>();
  const [documents, setDocuments] = useState<DocumentSummary[]>([]);
  const [activeDocId, setActiveDocId] = useState("");
  const [activePageId, setActivePageId] = useState("page_main");
  const [activeDoc, setActiveDoc] = useState<ArchitectureDocument | null>(null);
  const [layout, setLayout] = useState<LayoutResult | null>(null);
  const [revision, setRevision] = useState(0);
  const [topoFp, setTopoFp] = useState("");
  const [versions, setVersions] = useState<VersionSummary[]>([]);
  const [historyCursor, setHistoryCursor] = useState<HistoryCursorDto | null>(null);
  const [iconAssetBySlug, setIconAssetBySlug] = useState<Record<string, string>>({});
  const [catalogEntries, setCatalogEntries] = useState<CatalogIconEntry[]>([]);
  const [catalogMetadata, setCatalogMetadata] = useState<CatalogMetadataResponse | null>(null);
  const [catalogRevision, setCatalogRevision] = useState(0);
  const [fitSignal, setFitSignal] = useState(0);
  const [busy, setBusy] = useState(false);
  const [browserOffline, setBrowserOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false
  );
  const [banner, setBanner] = useState<WorkspaceBannerState | null>(null);
  const [deepLinkProposalId, setDeepLinkProposalId] = useState<string>(() => readProposalIdFromHash());
  const pendingProposalIdRef = useRef<string>(readProposalIdFromHash());
  const { toasts, pushToast, dismissToast, pauseToast, resumeToast } = useToastQueue();

  const showInfo = useCallback(
    (text: string) => {
      setBanner({ kind: "info", text });
      pushToast("info", text);
    },
    [pushToast]
  );
  const showError = useCallback((err: unknown) => {
    const code = extractErrorCode(err);
    const text = err instanceof Error ? err.message : String(err);
    setBanner({ kind: "error", text, ...(code ? { code } : {}) });
  }, []);
  const triggerFit = useCallback(() => setFitSignal((s) => s + 1), []);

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
  const cbRef = useRef({ onAiProgressEvent, onAiDeltaEvent, onSseEvent, onSseStatusChange });
  cbRef.current = { onAiProgressEvent, onAiDeltaEvent, onSseEvent, onSseStatusChange };

  const syncLatestDocState = useCallback(
    (docId: string, doc: ArchitectureDocument | null, rev: number, nextTopoFp: string, nextFullFp: string, nextLayout: LayoutResult | null, explicitPageId?: string) => {
      const resolvedLayout = doc === null ? null : nextLayout ?? latestDocRef.current.layout;
      const fallback = doc?.pages?.[0]?.id ?? "page_main";
      const resolvedPageId = explicitPageId ?? resolvedLayout?.page_id ?? (doc?.pages?.some((p) => p.id === latestDocRef.current.pageId) ? latestDocRef.current.pageId : fallback);
      latestDocRef.current = { docId, revision: rev, topoFp: nextTopoFp, fullFp: nextFullFp, pageId: resolvedPageId, doc, layout: resolvedLayout };
      return resolvedPageId;
    },
    []
  );

  const commitDocState = useCallback(
    (docId: string, doc: ArchitectureDocument, rev: number, nextTopoFp: string, nextFullFp: string, nextLayout: LayoutResult | null, opts?: CommitDocOptions) => {
      const pid = syncLatestDocState(docId, doc, rev, nextTopoFp, nextFullFp, nextLayout, opts?.pageId);
      if (opts?.selectDoc) setActiveDocId(docId);
      setActivePageId(pid);
      if (opts?.selectDoc || opts?.pageId) {
        const first = doc.pages[0]?.id;
        writeDocIdToHash(docId, first && pid !== first ? pid : undefined, pendingProposalIdRef.current || undefined);
      }
      setActiveDoc(doc); setRevision(rev); setTopoFp(nextTopoFp); setLayout(nextLayout);
      setDocuments((prev) =>
        prev.map((d) =>
          d.id === docId
            ? opts?.summary ?? { ...d, document_revision: rev, title: doc.meta.title, page_count: doc.pages.length }
            : d
        )
      );
      if (opts?.clearSelection) onClearSelection();
      if (opts?.fit) setFitSignal((s) => s + 1);
    },
    [syncLatestDocState, onClearSelection]
  );

  const clearDeepLinkProposal = useCallback(() => {
    pendingProposalIdRef.current = "";
    setDeepLinkProposalId("");
    const cur = latestDocRef.current;
    const first = cur.doc?.pages[0]?.id;
    writeDocIdToHash(cur.docId, cur.docId && first && cur.pageId !== first ? cur.pageId : undefined, null);
  }, []);

  const syncVersions = useCallback(
    (next: React.SetStateAction<VersionSummary[]>) => {
      setVersions(next);
      const id = latestDocRef.current.docId;
      setHistoryCursor(id ? api.getCachedHistoryCursor?.(id) ?? null : null);
    },
    [api]
  );

  const refreshDocLists = useCallback(
    async (docId: string) => {
      const [docs, vers] = await Promise.all([api.listDocuments(), api.listVersions(docId)]);
      setDocuments(docs);
      syncVersions(vers);
    },
    [api, syncVersions]
  );

  const enqueueWrite = useCallback((task: () => Promise<void>) => {
    writeQueueRef.current = writeQueueRef.current.then(task, task);
    return writeQueueRef.current;
  }, []);

  const clearDocState = useCallback(() => {
    syncLatestDocState("", null, 0, "", "", null);
    setActiveDocId(""); setActivePageId("page_main"); setActiveDoc(null);
    setRevision(0); setTopoFp(""); setLayout(null); setVersions([]); setHistoryCursor(null);
    writeDocIdToHash("", undefined, pendingProposalIdRef.current || null);
  }, [syncLatestDocState]);

  const loadDocument = useCallback(
    async (docId: string, opts?: { autoResetExample?: boolean; pageId?: string }) => {
      onClearProposal();
      if (!docId) { clearDocState(); onClearSelection(); return; }
      const requestedPageId =
        opts?.pageId ?? (docId === latestDocRef.current.docId ? latestDocRef.current.pageId : readPageIdFromHash()) ?? "";
      let layoutRes;
      try {
        layoutRes = await api.getLayout(docId, requestedPageId || undefined);
      } catch (err) {
        if (!requestedPageId) throw err;
        layoutRes = await api.getLayout(docId);
      }
      if (opts?.autoResetExample && isExampleDocument(layoutRes.document)) {
        const { execResetExample } = await import("./documentMutationActions");
        await execResetExample({ api, commitDocState, refreshDocLists, showInfo }, docId);
        return;
      }
      const vers = await api.listVersions(docId);
      const nextLayout = (requestedPageId ? layoutRes.layouts.find((l) => l.page_id === requestedPageId) : undefined) ?? layoutRes.layouts[0] ?? null;
      const resolvedPageId = nextLayout?.page_id ?? layoutRes.document.pages[0]?.id ?? "page_main";
      commitDocState(
        docId, layoutRes.document, layoutRes.document_revision,
        layoutRes.topology_fingerprint || nextLayout?.topology_fingerprint || "",
        layoutRes.full_fingerprint || nextLayout?.full_fingerprint || "",
        nextLayout, { selectDoc: true, pageId: resolvedPageId, clearSelection: true, fit: true }
      );
      syncVersions(vers);
    },
    [api, clearDocState, onClearProposal, onClearSelection, commitDocState, refreshDocLists, showInfo, syncVersions]
  );

  const handleSwitchPage = useCallback(
    async (pageId: string) => {
      const curDocId = latestDocRef.current.docId;
      if (!curDocId || !pageId || pageId === latestDocRef.current.pageId) return;
      const { execSwitchPage } = await import("./documentMutationActions");
      await execSwitchPage({ api, curDocId, pageId, onClearSelection, commitDocState, setBusy, showError });
    },
    [api, onClearSelection, commitDocState, showError]
  );

  const refreshAll = useCallback(
    async (preferredDocId?: string, opts?: { autoResetExample?: boolean }) => {
      try {
        const deepLink = readDeepLinkFromLocation();
        if (deepLink.proposalId) {
          pendingProposalIdRef.current = deepLink.proposalId;
          setDeepLinkProposalId(deepLink.proposalId);
        }
        const [health, docs, catalog, metadata] = await Promise.all([
          api.getHealth(),
          api.listDocuments(),
          api.searchCatalog("", 1000).catch(() => null),
          api.getCatalogMetadata().catch(() => null)
        ]);
        setNetworkState(health.network_state);
        const resolvedCatalogMode = catalog?.asset_mode ?? health.catalog_asset_mode ?? "metadata-only";
        setCatalogMode(resolvedCatalogMode);
        if (health.capabilities) setCapabilities(health.capabilities);
        setDocuments(docs);
        if (metadata) setCatalogMetadata(metadata);
        if (catalog) {
          setCatalogEntries(catalog.results);
          setIconAssetBySlug(
            resolvedCatalogMode === "with-assets" ? buildIconAssetIndex(catalog.results) : {}
          );
        }
        const curId = latestDocRef.current.docId;
        const targetId =
          preferredDocId ??
          (curId && docs.some((d) => d.id === curId)
            ? curId
            : deepLink.docId && docs.some((d) => d.id === deepLink.docId)
              ? deepLink.docId
              : docs.find((d) => !isExampleDocumentId(d.id))?.id ?? "");
        if (targetId) {
          await loadDocument(targetId, {
            autoResetExample: opts?.autoResetExample,
            pageId: targetId === deepLink.docId && deepLink.pageId ? deepLink.pageId : undefined
          });
        } else {
          clearDocState();
        }
      } catch (err) {
        showError(err);
      }
    },
    [api, clearDocState, loadDocument, showError]
  );

  const fnRef = useRef({ refreshAll, loadDocument, handleSwitchPage });
  fnRef.current = { refreshAll, loadDocument, handleSwitchPage };

  useEffect(() => {
    void fnRef.current.refreshAll(undefined, { autoResetExample: true });
  }, [api]);

  useEffect(() => {
    const onHashChange = () => {
      const next = readDeepLinkFromLocation();
      if (next.proposalId) {
        pendingProposalIdRef.current = next.proposalId;
        setDeepLinkProposalId(next.proposalId);
      }
      const cur = latestDocRef.current;
      if (next.docId && next.docId !== cur.docId) {
        void fnRef.current.loadDocument(next.docId, { pageId: next.pageId || undefined }).catch(() => undefined);
      } else if (next.pageId && next.pageId !== cur.pageId && cur.doc?.pages.some((p) => p.id === next.pageId)) {
        void fnRef.current.handleSwitchPage(next.pageId);
      }
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, []);

  useEffect(() => {
    return api.subscribeEvents(
      (env) => {
        if (env.event === "ai_progress") {
          cbRef.current.onAiProgressEvent(env.data as unknown as AiProgressEvent);
          return;
        }
        if (env.event === "ai_delta") {
          cbRef.current.onAiDeltaEvent?.(env.data as unknown as AiDeltaEvent);
          return;
        }
        cbRef.current.onSseEvent?.(env);
        if (!INTERNAL_SSE_MUTATIONS.has(env.event)) {
          void api.listDocuments().then(setDocuments).catch(() => undefined);
        }
      },
      {
        onStatusChange: (ok) => cbRef.current.onSseStatusChange?.(ok),
        onSessionExpired: () =>
          setBanner({
            kind: "error",
            code: "SESSION_EXPIRED",
            text: "Session expired. Reload page to refresh token."
          })
      }
    );
  }, [api]);

  useEffect(() => {
    const onOffline = () => setBrowserOffline(true);
    const onOnline = () => { setBrowserOffline(false); void refreshAll(); };
    window.addEventListener("offline", onOffline);
    window.addEventListener("online", onOnline);
    return () => { window.removeEventListener("offline", onOffline); window.removeEventListener("online", onOnline); };
  }, [refreshAll]);

  const actions = useDocumentActions({
    api,
    resolvedTheme,
    activeDocId,
    documents,
    latestDocRef,
    enqueueWrite,
    syncLatestDocState,
    commitDocState,
    setDocuments,
    setVersions: syncVersions,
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
  });

  return {
    networkState, catalogMode, capabilities, documents, setDocuments,
    activeDocId, activePageId, activeDoc, layout, revision, topoFp,
    versions, setVersions: syncVersions, historyCursor, setHistoryCursor,
    iconAssetBySlug, catalogEntries, catalogMetadata, catalogRevision,
    fitSignal, triggerFit, busy, setBusy, browserOffline, banner, setBanner,
    deepLinkProposalId, clearDeepLinkProposal,
    toasts, pushToast, dismissToast, pauseToast, resumeToast,
    showInfo, showError, latestDocRef, enqueueWrite, commitDocState,
    refreshDocLists, loadDocument, handleSwitchPage, refreshAll, ...actions
  };
}
