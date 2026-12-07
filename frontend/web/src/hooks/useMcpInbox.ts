import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { LayoutResult, McpProposalPreviewDto, McpProposalSummaryDto, SseEnvelope, WorkbenchTab } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { McpActionCtx } from "./mcpInboxActions";
import type { CaptureConflictFn } from "./useConflictRecovery";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface ExternalUpdateNotice {
  docId: string;
  fromRevision: number;
  toRevision: number;
}

export interface UseMcpInboxOptions {
  api: LocalCanvasApiPort;
  activeDocId: string;
  activeRevision: number;
  activePageId: string;
  fallbackLayout: LayoutResult | null;
  busy: boolean;
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  setRedoStack: React.Dispatch<React.SetStateAction<string[]>>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  triggerFit: () => void;
  setActiveTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onClearOtherPreviews: () => void;
  onRevisionConflict?: CaptureConflictFn;
}

const loadMcpActions = () => import("./mcpInboxActions");

export function useMcpInbox(opts: UseMcpInboxOptions) {
  const { api, activeDocId, activeRevision, activePageId, fallbackLayout, busy, latestDocRef, setRedoStack, refreshAll, triggerFit, setActiveTab, setBusy, showInfo, showError, onClearOtherPreviews, onRevisionConflict } = opts;
  const [inboxOpen, setInboxOpen] = useState(false);
  const [proposals, setProposals] = useState<McpProposalSummaryDto[]>([]);
  const [mcpPreview, setMcpPreview] = useState<McpProposalPreviewDto | null>(null);
  const [mcpPreviewDiff, setMcpPreviewDiff] = useState<PreviewDiffSets | undefined>(undefined);
  const [externalUpdate, setExternalUpdate] = useState<ExternalUpdateNotice | null>(null);
  const [sseDegraded, setSseDegraded] = useState(false);
  const activeDocIdRef = useRef(activeDocId);
  activeDocIdRef.current = activeDocId;
  const reloadTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const refreshProposals = useCallback(async () => {
    if (typeof api.listMcpProposals !== "function") { setProposals([]); return; }
    try { setProposals((await api.listMcpProposals(null)).proposals ?? []); } catch { /* ignore */ }
  }, [api]);

  useEffect(() => {
    setMcpPreview(null);
    setExternalUpdate(null);
    if (reloadTimerRef.current !== null) { clearTimeout(reloadTimerRef.current); reloadTimerRef.current = null; }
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
        latestDocRef,
        setExternalUpdate,
        setMcpPreview,
        refreshAll,
        refreshProposals,
        scheduleProposalReload: () => {
          if (reloadTimerRef.current !== null) clearTimeout(reloadTimerRef.current);
          reloadTimerRef.current = setTimeout(() => { reloadTimerRef.current = null; void refreshProposals(); }, 250);
        }
      })
    );
  }, [latestDocRef, refreshAll, refreshProposals]);

  const getCtx = useCallback((): McpActionCtx => ({
    api, activeDocId: activeDocIdRef.current, proposals, mcpPreview, latestDocRef,
    setInboxOpen, setMcpPreview, setExternalUpdate: () => setExternalUpdate(null),
    setRedoStack, refreshAll, refreshProposals, triggerFit, setActiveTab, setBusy,
    showInfo, showError, onClearOtherPreviews, onRevisionConflict
  }), [api, proposals, mcpPreview, latestDocRef, setRedoStack, refreshAll, refreshProposals, triggerFit, setActiveTab, setBusy, showInfo, showError, onClearOtherPreviews, onRevisionConflict]);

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

  return { inboxOpen, setInboxOpen, proposals, pendingCount, mcpPreview, mcpPreviewLayout, mcpPreviewOverlay, mcpPreviewDiff, clearMcpPreview, externalUpdate, dismissExternalUpdate, reloadExternalUpdate, refreshProposals, previewProposal, approveProposal, rejectProposal, handleSseEvent, handleSseStatusChange };
}
