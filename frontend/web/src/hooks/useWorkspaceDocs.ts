/**
 * Workspace document state, bootstrap hydration, CAS serial write queue, SSE sync,
 * and live online/offline listeners (zero stale closure).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type {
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
  SessionModelProfile,
  SseEnvelope,
  VersionSummary,
  WorkbenchTab
} from "../api/types";
import type { CaptureConflictFn } from "./useConflictRecovery";
import {
  buildIconAssetIndex,
  isExampleDocument,
  isExampleDocumentId,
  readDocIdFromHash,
  readPageIdFromHash,
  useDocumentActions,
  writeDocIdToHash
} from "./useDocumentActions";
import { useToastQueue } from "./useToastQueue";

export { isExampleDocument, isExampleDocumentId };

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
}

export interface UseWorkspaceDocsOptions {
  api: LocalCanvasApiPort;
  resolvedTheme: ResolvedTheme;
  onSessionModelsLoaded: (models: SessionModelProfile[]) => void;
  onAiProgressEvent: (event: AiProgressEvent) => void;
  onSseEvent?: (event: SseEnvelope) => void;
  onSseStatusChange?: (connected: boolean) => void;
  onClearProposal: () => void;
  onClearSelection: () => void;
  onSwitchTab: (tab: WorkbenchTab) => void;
  onRevisionConflict?: CaptureConflictFn;
}

export function useWorkspaceDocs({
  api,
  resolvedTheme,
  onSessionModelsLoaded,
  onAiProgressEvent,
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
  const [banner, setBanner] = useState<{ kind: "info" | "error"; text: string } | null>(null);
  const { toasts, pushToast, dismissToast, pauseToast, resumeToast } = useToastQueue();

  const showInfo = useCallback(
    (text: string) => {
      setBanner({ kind: "info", text });
      pushToast("info", text);
    },
    [pushToast]
  );
  const showError = useCallback(
    (err: unknown) =>
      setBanner({ kind: "error", text: err instanceof Error ? err.message : String(err) }),
    []
  );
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
  const aiProgressCallbackRef = useRef(onAiProgressEvent);
  aiProgressCallbackRef.current = onAiProgressEvent;
  const sseEventCallbackRef = useRef(onSseEvent);
  sseEventCallbackRef.current = onSseEvent;
  const sseStatusCallbackRef = useRef(onSseStatusChange);
  sseStatusCallbackRef.current = onSseStatusChange;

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
        writeDocIdToHash(docId, first && pid !== first ? pid : undefined);
      }
      setActiveDoc(doc); setRevision(rev); setTopoFp(nextTopoFp); setLayout(nextLayout);
      if (opts?.clearSelection) onClearSelection();
      if (opts?.fit) setFitSignal((s) => s + 1);
    },
    [syncLatestDocState, onClearSelection]
  );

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
    setRevision(0); setTopoFp(""); setLayout(null); setVersions([]); setHistoryCursor(null); writeDocIdToHash("");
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
      const [health, docs, models, catalog, metadata] = await Promise.all([
        api.getHealth(),
        api.listDocuments(),
        api.listSessionModels().catch(() => []),
        api.searchCatalog("", 1000).catch(() => null),
        api.getCatalogMetadata().catch(() => null)
      ]);
      setNetworkState(health.network_state);
      const resolvedCatalogMode = catalog?.asset_mode ?? health.catalog_asset_mode ?? "metadata-only";
      setCatalogMode(resolvedCatalogMode);
      if (health.capabilities) setCapabilities(health.capabilities);
      setDocuments(docs);
      onSessionModelsLoaded(models);
      if (metadata) setCatalogMetadata(metadata);
      if (catalog) {
        setCatalogEntries(catalog.results);
        setIconAssetBySlug(
          resolvedCatalogMode === "with-assets" ? buildIconAssetIndex(catalog.results) : {}
        );
      }
      const hashDocId = readDocIdFromHash(), curId = latestDocRef.current.docId;
      const targetId = preferredDocId ?? (curId && docs.some((d) => d.id === curId) ? curId : hashDocId && docs.some((d) => d.id === hashDocId) ? hashDocId : docs.find((d) => !isExampleDocumentId(d.id))?.id ?? "");
      if (targetId) await loadDocument(targetId, { autoResetExample: opts?.autoResetExample });
      else clearDocState();
      } catch (err) {
        showError(err);
      }
    },
    [api, clearDocState, loadDocument, onSessionModelsLoaded, showError]
  );

  const refreshAllRef = useRef(refreshAll);
  refreshAllRef.current = refreshAll;

  useEffect(() => {
    void refreshAllRef.current(undefined, { autoResetExample: true });
  }, [api]);

  useEffect(() => {
    return api.subscribeEvents(
      (env) => {
        if (env.event === "ai_progress") {
          aiProgressCallbackRef.current(env.data as unknown as AiProgressEvent);
          return;
        }
        sseEventCallbackRef.current?.(env);
        if (env.event !== "connected" && env.event !== "mcp_proposals_changed" && env.event !== "mcp_proposal_decided") {
          void api.listDocuments().then(setDocuments).catch(() => undefined);
        }
      },
      { onStatusChange: (ok) => sseStatusCallbackRef.current?.(ok) }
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
    networkState,
    catalogMode,
    capabilities,
    documents,
    setDocuments,
    activeDocId,
    activePageId,
    activeDoc,
    layout,
    revision,
    topoFp,
    versions,
    setVersions: syncVersions,
    historyCursor,
    setHistoryCursor,
    iconAssetBySlug,
    catalogEntries,
    catalogMetadata,
    catalogRevision,
    fitSignal,
    triggerFit,
    busy,
    setBusy,
    browserOffline,
    banner,
    setBanner,
    toasts,
    pushToast,
    dismissToast,
    pauseToast,
    resumeToast,
    showInfo,
    showError,
    latestDocRef,
    enqueueWrite,
    commitDocState,
    refreshDocLists,
    loadDocument,
    handleSwitchPage,
    refreshAll,
    ...actions
  };
}
