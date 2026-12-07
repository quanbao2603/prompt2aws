import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { ApiClientError, isAlreadyDecidedProposalError, type LocalCanvasApiPort } from "../api/client";
import type { LayoutResult, McpProposalDiffDto, McpProposalPreviewDto, McpProposalSummaryDto, SseEnvelope, WorkbenchTab } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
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

function toPreviewDiffSets(diff?: McpProposalDiffDto | null): PreviewDiffSets | undefined {
  if (!diff) return undefined;
  const join = (...lists: Array<string[] | undefined>) => new Set(lists.flatMap((a) => a ?? []));
  return {
    addedNodes: join(diff.added_nodes, diff.added_ids),
    updatedNodes: join(diff.updated_nodes, diff.moved_nodes, diff.updated_ids),
    deletedNodes: join(diff.deleted_nodes, diff.deleted_ids),
    addedContainers: join(diff.added_containers, diff.added_ids),
    updatedContainers: join(diff.updated_containers, diff.updated_ids),
    deletedContainers: join(diff.deleted_containers, diff.deleted_ids),
    addedEdges: join(diff.added_edges, diff.added_ids),
    updatedEdges: join(diff.updated_edges, diff.updated_ids),
    deletedEdges: join(diff.deleted_edges, diff.deleted_ids)
  };
}

export function useMcpInbox(opts: UseMcpInboxOptions) {
  const { api, activeDocId, activeRevision, activePageId, fallbackLayout, busy, latestDocRef, setRedoStack, refreshAll, triggerFit, setActiveTab, setBusy, showInfo, showError, onClearOtherPreviews, onRevisionConflict } = opts;
  const [inboxOpen, setInboxOpen] = useState(false);
  const [proposals, setProposals] = useState<McpProposalSummaryDto[]>([]);
  const [mcpPreview, setMcpPreview] = useState<McpProposalPreviewDto | null>(null);
  const [externalUpdate, setExternalUpdate] = useState<ExternalUpdateNotice | null>(null);
  const [sseDegraded, setSseDegraded] = useState(false);
  const activeDocIdRef = useRef(activeDocId);
  activeDocIdRef.current = activeDocId;
  const reloadTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const refreshProposals = useCallback(async () => {
    if (typeof api.listMcpProposals !== "function") { setProposals([]); return; }
    try {
      const res = await api.listMcpProposals(null);
      setProposals(res.proposals ?? []);
    } catch { /* Background refresh errors are suppressed; user actions report errors. */ }
  }, [api]);

  useEffect(() => {
    setMcpPreview(null);
    setExternalUpdate(null);
    if (reloadTimerRef.current !== null) { clearTimeout(reloadTimerRef.current); reloadTimerRef.current = null; }
    void refreshProposals();
  }, [activeDocId, refreshProposals]);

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
    if (env.event === "document_deleted") {
      if (eventDocId && eventDocId === latestDocRef.current.docId) {
        setExternalUpdate(null); setMcpPreview(null);
        void refreshAll();
      }
      void refreshProposals();
      return;
    }
    if (env.event === "mcp_proposals_changed" || env.event === "mcp_proposal_decided") {
      if (reloadTimerRef.current !== null) clearTimeout(reloadTimerRef.current);
      reloadTimerRef.current = setTimeout(() => { reloadTimerRef.current = null; void refreshProposals(); }, 250);
    }
  }, [latestDocRef, refreshAll, refreshProposals]);

  const previewProposal = useCallback(async (proposalId: string) => {
    const item = proposals.find((p) => p.proposal_id === proposalId);
    const targetDoc = item && !item.is_pre_document_draft && item.document_id === activeDocIdRef.current ? item.document_id : null;
    setBusy(true);
    try {
      const res = await api.previewMcpProposal(targetDoc, proposalId);
      onClearOtherPreviews();
      setMcpPreview(res);
      if (res.proposed_document && res.preview_kind !== "delete_impact") {
        setInboxOpen(false); setActiveTab("canvas"); triggerFit();
      }
    } catch (err) { showError(err); } finally { setBusy(false); }
  }, [api, onClearOtherPreviews, proposals, setActiveTab, setBusy, showError, triggerFit]);

  const approveProposal = useCallback(async (proposalId: string) => {
    const item = proposals.find((p) => p.proposal_id === proposalId);
    const activeId = activeDocIdRef.current;
    const itemDocId = item?.document_id ?? mcpPreview?.document_id ?? activeId;
    const targetDoc = item && !item.is_pre_document_draft && itemDocId === activeId && activeId ? activeId : null;
    const status = item?.status ?? (mcpPreview?.proposal_id === proposalId ? mcpPreview.status : undefined);
    const expectedRev = itemDocId === activeId ? latestDocRef.current.revision : (item?.base_revision ?? mcpPreview?.base_revision);
    setBusy(true);
    try {
      if (status !== "approved_by_human") {
        await api.decideMcpProposal(targetDoc, proposalId, { decision: "mark_approved", expected_document_revision: expectedRev });
      }
      const res = await api.decideMcpProposal(targetDoc, proposalId, { decision: "approve", expected_document_revision: expectedRev });
      setMcpPreview(null); setInboxOpen(false); setExternalUpdate(null); setRedoStack([]);
      const nextId = res.deleted ? (itemDocId === activeId ? undefined : (activeId || undefined)) : (res.summary?.id ?? res.document?.meta?.id ?? res.document_id ?? (activeId || undefined));
      await refreshAll(nextId);
      await refreshProposals();
      setActiveTab("canvas");
      showInfo(res.deleted ? `Deleted document via proposal "${proposalId}".` : `Approved & committed proposal "${proposalId}".`);
    } catch (err) {
      if (!onRevisionConflict?.(err, { source: "mcp_commit", docId: itemDocId || activeId, expectedRevision: expectedRev ?? 0 })) {
        showError(isAlreadyDecidedProposalError(err) ? new ApiClientError(err.status, err.code, "Proposal was already committed/decided.") : err);
      }
    } finally { setBusy(false); }
  }, [api, latestDocRef, mcpPreview, onRevisionConflict, proposals, refreshAll, refreshProposals, setActiveTab, setBusy, setRedoStack, showError, showInfo]);

  const rejectProposal = useCallback(async (proposalId: string) => {
    const item = proposals.find((p) => p.proposal_id === proposalId);
    const activeId = activeDocIdRef.current;
    const itemDocId = item?.document_id ?? activeId;
    const targetDoc = item && !item.is_pre_document_draft && itemDocId === activeId && activeId ? activeId : null;
    const expectedRev = itemDocId === activeId ? latestDocRef.current.revision : item?.base_revision;
    setBusy(true);
    try {
      await api.decideMcpProposal(targetDoc, proposalId, { decision: "reject", expected_document_revision: expectedRev });
      setMcpPreview((prev) => (prev?.proposal_id === proposalId ? null : prev));
      await refreshProposals();
      showInfo(`Rejected MCP proposal "${proposalId}".`);
    } catch (err) {
      if (!onRevisionConflict?.(err, { source: "mcp_commit", docId: itemDocId || activeId, expectedRevision: expectedRev ?? 0 })) {
        showError(isAlreadyDecidedProposalError(err) ? new ApiClientError(err.status, err.code, "Proposal was already committed/decided.") : err);
      }
    } finally { setBusy(false); }
  }, [api, latestDocRef, onRevisionConflict, proposals, refreshProposals, setBusy, showError, showInfo]);

  const dismissExternalUpdate = useCallback(() => setExternalUpdate(null), []);
  const reloadExternalUpdate = useCallback(async () => {
    const docId = activeDocIdRef.current;
    setExternalUpdate(null);
    await refreshAll(docId || undefined);
  }, [refreshAll]);
  const clearMcpPreview = useCallback(() => setMcpPreview(null), []);
  const pendingCount = useMemo(() => proposals.filter((p) => p.status === "pending_approval" || p.status === "approved_by_human").length, [proposals]);
  const mcpPreviewDiff = useMemo(() => toPreviewDiffSets(mcpPreview?.diff), [mcpPreview]);
  const mcpPreviewLayout = useMemo(
    () => (mcpPreview ? mcpPreview.page_layouts?.find((l) => l.page_id === activePageId) ?? mcpPreview.page_layouts?.[0] ?? fallbackLayout : null),
    [mcpPreview, activePageId, fallbackLayout]
  );
  const mcpPreviewOverlay = useMemo(() => {
    if (!mcpPreview || !mcpPreview.proposed_document || !mcpPreviewLayout || mcpPreview.preview_kind === "delete_impact") return undefined;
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
