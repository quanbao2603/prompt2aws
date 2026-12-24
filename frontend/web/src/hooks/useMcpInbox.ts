import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type {
  DocumentSummary,
  LayoutResult,
  McpProposalPreviewDto,
  McpProposalSummaryDto,
  SseEnvelope,
  WorkbenchTab
} from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { McpActionCtx, McpInboxApiPort } from "./actions/mcpInboxActions";
import type { CaptureConflictFn } from "./ai/useConflictRecovery";
import type { LatestDocSnapshot } from "./document/useActiveDocumentState";
import type { WorkspaceSessionListener } from "./document/useWorkspaceSession";

export interface ExternalUpdateNotice {
  docId: string;
  fromRevision: number;
  toRevision: number;
}

export type { McpInboxApiPort };

export interface UseMcpInboxOptions {
  api: McpInboxApiPort;
  activeDocId: string;
  activeRevision: number;
  activePageId: string;
  fallbackLayout: LayoutResult | null;
  busy: boolean;
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  deepLinkProposalId?: string;
  onClearDeepLinkProposal?: () => void;
  onDocumentsReconciled?: (docs: DocumentSummary[]) => void;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  triggerFit: () => void;
  setActiveTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onClearOtherPreviews: () => void;
  onRevisionConflict?: CaptureConflictFn;
  subscribeSessionEvents?: (listener: WorkspaceSessionListener) => () => void;
}

const loadMcpActions = () => import("./actions/mcpInboxActions");

export function useMcpInbox(opts: UseMcpInboxOptions) {
  const {
    api, activeDocId, activeRevision, activePageId, fallbackLayout, busy, latestDocRef,
    deepLinkProposalId, onClearDeepLinkProposal, onDocumentsReconciled,
    refreshAll, triggerFit, setActiveTab, setBusy, showInfo, showError,
    onClearOtherPreviews, onRevisionConflict, subscribeSessionEvents
  } = opts;
  const [inboxOpen, setInboxOpenState] = useState(false);
  const [proposals, setProposals] = useState<McpProposalSummaryDto[]>([]);
  const [highlightedProposalId, setHighlightedProposalId] = useState<string | null>(null);
  const [mcpPreview, setMcpPreview] = useState<McpProposalPreviewDto | null>(null);
  const [mcpPreviewDiff, setMcpPreviewDiff] = useState<PreviewDiffSets | undefined>(undefined);
  const [externalUpdate, setExternalUpdate] = useState<ExternalUpdateNotice | null>(null);
  const [sseDegraded, setSseDegraded] = useState(false);
  const activeDocIdRef = useRef(activeDocId);
  activeDocIdRef.current = activeDocId;
  const reloadTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const handledDeepLinkRef = useRef("");
  const prevActiveDocIdRef = useRef(activeDocId);
  const pendingProposalIdRef = useRef(deepLinkProposalId?.trim() ?? "");
  pendingProposalIdRef.current = deepLinkProposalId?.trim() ?? "";

  const setInboxOpen = useCallback(
    (next: boolean) => {
      setInboxOpenState(next);
      if (!next) {
        setHighlightedProposalId(null);
        if (deepLinkProposalId) onClearDeepLinkProposal?.();
      }
    },
    [deepLinkProposalId, onClearDeepLinkProposal]
  );

  const refreshProposals = useCallback(async () => {
    try { setProposals((await api.listMcpProposals(null)).proposals ?? []); } catch { /* ignore */ }
  }, [api]);

  useEffect(() => {
    const prevDocId = prevActiveDocIdRef.current;
    prevActiveDocIdRef.current = activeDocId;
    const isColdBootDocLoad = prevDocId === "" && activeDocId !== "";
    if (prevDocId !== activeDocId) {
      setMcpPreview((cur) => {
        if (!cur) return null;
        const activeDeepLinkPid = pendingProposalIdRef.current || handledDeepLinkRef.current;
        if (isColdBootDocLoad && activeDeepLinkPid && cur.proposal_id === activeDeepLinkPid) {
          return cur;
        }
        return null;
      });
      setExternalUpdate(null);
      if (reloadTimerRef.current !== null) { clearTimeout(reloadTimerRef.current); reloadTimerRef.current = null; }
    }
    void refreshProposals();
  }, [activeDocId, refreshProposals]);

  useEffect(() => {
    if (!mcpPreview?.diff) { setMcpPreviewDiff(undefined); return; }
    let cancelled = false;
    void loadMcpActions().then(({ toMcpPreviewDiffSets }) => {
      if (!cancelled) setMcpPreviewDiff(toMcpPreviewDiffSets(mcpPreview.diff));
    });
    return () => { cancelled = true; };
  }, [mcpPreview]);

  useEffect(() => {
    if (externalUpdate && activeDocId === externalUpdate.docId && activeRevision >= externalUpdate.toRevision) {
      setExternalUpdate(null);
    }
  }, [activeDocId, activeRevision, externalUpdate]);

  useEffect(() => {
    if (!sseDegraded) return undefined;
    const id = setInterval(() => { void refreshProposals(); }, 10_000);
    return () => clearInterval(id);
  }, [sseDegraded, refreshProposals]);

  useEffect(() => () => { if (reloadTimerRef.current !== null) clearTimeout(reloadTimerRef.current); }, []);

  const handleSseStatusChange = useCallback((connected: boolean) => setSseDegraded(!connected), []);

  const handleSseEvent = useCallback((env: SseEnvelope) => {
    setSseDegraded(false);
    const data = env.data ?? {};
    const eventDocId = typeof data.document_id === "string" ? data.document_id : "";
    if (env.event === "external_doc_updated") {
      const rev = Number(data.revision ?? 0);
      const cur = latestDocRef.current;
      if (eventDocId && eventDocId === cur.docId && Number.isFinite(rev) && rev > cur.revision) {
        setExternalUpdate((prev) => ({
          docId: eventDocId,
          fromRevision: prev && prev.docId === eventDocId ? prev.fromRevision : cur.revision,
          toRevision: prev && prev.docId === eventDocId ? Math.max(prev.toRevision, rev) : rev
        }));
      }
      return;
    }
    void loadMcpActions().then(({ execMcpSseEvent }) =>
      execMcpSseEvent(env, {
        api,
        latestDocRef,
        setExternalUpdate,
        setMcpPreview,
        onDocumentsReconciled,
        refreshAll,
        refreshProposals,
        scheduleProposalReload: () => {
          if (reloadTimerRef.current !== null) clearTimeout(reloadTimerRef.current);
          reloadTimerRef.current = setTimeout(() => { reloadTimerRef.current = null; void refreshProposals(); }, 250);
        }
      })
    );
  }, [api, latestDocRef, onDocumentsReconciled, refreshAll, refreshProposals]);

  useEffect(() => {
    if (!subscribeSessionEvents) return undefined;
    return subscribeSessionEvents((ev) => {
      if (ev.type === "sse_status") {
        handleSseStatusChange(ev.connected);
      } else if (ev.type === "sse" && ev.envelope.event !== "ai_progress" && ev.envelope.event !== "ai_delta") {
        handleSseEvent(ev.envelope);
      }
    });
  }, [subscribeSessionEvents, handleSseEvent, handleSseStatusChange]);

  const clearMatchedDeepLink = useCallback(
    (pid: string) => {
      if (pid === deepLinkProposalId) onClearDeepLinkProposal?.();
      setHighlightedProposalId((cur) => (cur === pid ? null : cur));
    },
    [deepLinkProposalId, onClearDeepLinkProposal]
  );

  const getCtx = useCallback((): McpActionCtx => ({
    api, activeDocId: activeDocIdRef.current, proposals, mcpPreview, latestDocRef,
    setInboxOpen, setMcpPreview, setExternalUpdate: () => setExternalUpdate(null),
    refreshAll, refreshProposals, triggerFit, setActiveTab, setBusy,
    showInfo, showError, onClearOtherPreviews, onRevisionConflict,
    onClearDeepLinkProposal: clearMatchedDeepLink
  }), [api, proposals, mcpPreview, latestDocRef, setInboxOpen, refreshAll, refreshProposals, triggerFit, setActiveTab, setBusy, showInfo, showError, onClearOtherPreviews, onRevisionConflict, clearMatchedDeepLink]);

  const getCtxRef = useRef(getCtx);
  getCtxRef.current = getCtx;

  useEffect(() => {
    const pid = deepLinkProposalId?.trim() ?? "";
    if (!pid) {
      handledDeepLinkRef.current = "";
      return;
    }
    if (handledDeepLinkRef.current === pid) return;
    handledDeepLinkRef.current = pid;
    setInboxOpenState(true);
    setHighlightedProposalId(pid);
    void refreshProposals();
    void loadMcpActions().then(({ execPreviewMcpProposal }) =>
      execPreviewMcpProposal(getCtxRef.current(), pid, { keepInboxOpen: true })
    );
  }, [api, deepLinkProposalId, refreshProposals]);

  const decide = useCallback(
    (kind: "approve" | "reject") => async (id: string) => (await loadMcpActions()).execDecideMcpProposal(getCtx(), id, kind),
    [getCtx]
  );
  const previewProposal = useCallback(async (id: string) => (await loadMcpActions()).execPreviewMcpProposal(getCtx(), id), [getCtx]);
  const approveProposal = useMemo(() => decide("approve"), [decide]);
  const rejectProposal = useMemo(() => decide("reject"), [decide]);
  const dismissExternalUpdate = useCallback(() => setExternalUpdate(null), []);
  const reloadExternalUpdate = useCallback(async () => {
    setExternalUpdate(null);
    await refreshAll(activeDocIdRef.current || undefined);
  }, [refreshAll]);
  const clearMcpPreview = useCallback(() => setMcpPreview(null), []);
  const pendingCount = useMemo(() => proposals.filter((p) => p.status === "pending_approval" || p.status === "approved_by_human").length, [proposals]);
  const mcpPreviewLayout = useMemo(
    () => (mcpPreview ? mcpPreview.page_layouts?.find((l) => l.page_id === activePageId) ?? mcpPreview.page_layouts?.[0] ?? fallbackLayout : null),
    [mcpPreview, activePageId, fallbackLayout]
  );
  const mcpPreviewOverlay = useMemo(() => {
    if (!mcpPreview?.proposed_document || !mcpPreviewLayout || mcpPreview.preview_kind === "delete_impact") return undefined;
    const expired = mcpPreview.status === "expired" || (typeof mcpPreview.expires_at_epoch_secs === "number" && mcpPreview.expires_at_epoch_secs <= Math.floor(Date.now() / 1000));
    return {
      active: true,
      summary: mcpPreview.diff?.patch_summary ?? mcpPreview.diff?.summary ?? `MCP ${mcpPreview.proposal_id}`,
      busy,
      onApprove: expired ? undefined : () => void approveProposal(mcpPreview.proposal_id),
      onDiscard: clearMcpPreview
    };
  }, [mcpPreview, mcpPreviewLayout, busy, approveProposal, clearMcpPreview]);

  return {
    inboxOpen, setInboxOpen, proposals, pendingCount, highlightedProposalId,
    mcpPreview, mcpPreviewLayout, mcpPreviewOverlay, mcpPreviewDiff, clearMcpPreview,
    externalUpdate, dismissExternalUpdate, reloadExternalUpdate, refreshProposals,
    previewProposal, approveProposal, rejectProposal, handleSseEvent, handleSseStatusChange
  };
}
