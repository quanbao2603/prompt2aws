/**
 * Lazy-loaded MCP Approval Inbox actions (`previewProposal`, `approveProposal`, `rejectProposal`).
 */

import { ApiClientError, isAlreadyDecidedProposalError, type DocumentApiPort, type WorkbenchApiPort } from "../../api/client";
import type { McpProposalDiffDto, McpProposalPreviewDto, McpProposalSummaryDto, WorkbenchTab } from "../../api/types";
import type { PreviewDiffSets } from "../../canvas/layoutAdapter";
import type { CaptureConflictFn } from "../ai/useConflictRecovery";
import type { LatestDocSnapshot } from "../document/useWorkspaceDocs";

export type McpInboxApiPort = Pick<
  WorkbenchApiPort,
  "listMcpProposals" | "previewMcpProposal" | "decideMcpProposal"
> &
  Pick<DocumentApiPort, "listDocuments">;

export function toMcpPreviewDiffSets(diff?: McpProposalDiffDto | null): PreviewDiffSets | undefined {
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

export interface McpActionCtx {
  api: McpInboxApiPort;
  activeDocId: string;
  proposals: McpProposalSummaryDto[];
  mcpPreview: McpProposalPreviewDto | null;
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  setInboxOpen: (v: boolean) => void;
  setMcpPreview: React.Dispatch<React.SetStateAction<McpProposalPreviewDto | null>>;
  setExternalUpdate: (v: null) => void;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  refreshProposals: () => Promise<void>;
  triggerFit: () => void;
  setActiveTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onClearOtherPreviews: () => void;
  onRevisionConflict?: CaptureConflictFn;
  onClearDeepLinkProposal?: (proposalId: string) => void;
}

export async function execMcpSseEvent(
  env: { event: string; data?: Record<string, unknown> },
  ctx: {
    api: Pick<DocumentApiPort, "listDocuments">;
    latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
    setExternalUpdate: React.Dispatch<React.SetStateAction<{ docId: string; fromRevision: number; toRevision: number } | null>>;
    setMcpPreview: React.Dispatch<React.SetStateAction<McpProposalPreviewDto | null>>;
    onDocumentsReconciled?: (docs: import("../../api/types").DocumentSummary[]) => void;
    refreshAll: (preferredDocId?: string) => Promise<void>;
    refreshProposals: () => Promise<void>;
    scheduleProposalReload: () => void;
  }
) {
  const data = env.data ?? {};
  const eventDocId = typeof data.document_id === "string" ? data.document_id : "";
  if (env.event === "connected" || env.event === "external_workspace_changed") {
    void ctx.refreshProposals();
    try {
      const docs = await ctx.api.listDocuments();
      ctx.onDocumentsReconciled?.(docs);
      const cur = ctx.latestDocRef.current;
      if (cur.docId) {
        const match = docs.find((d) => d.id === cur.docId);
        if (match && match.document_revision > cur.revision) {
          ctx.setExternalUpdate((prev) => ({
            docId: cur.docId,
            fromRevision: prev && prev.docId === cur.docId ? prev.fromRevision : cur.revision,
            toRevision: prev && prev.docId === cur.docId ? Math.max(prev.toRevision, match.document_revision) : match.document_revision
          }));
        }
      }
    } catch {
      // Ignore transient reconciliation failure.
    }
  } else if (env.event === "document_deleted") {
    if (eventDocId && eventDocId === ctx.latestDocRef.current.docId) {
      ctx.setExternalUpdate(null);
      ctx.setMcpPreview(null);
      void ctx.refreshAll();
    }
    void ctx.refreshProposals();
  } else if (env.event === "mcp_proposals_changed" || env.event === "mcp_proposal_decided") {
    ctx.scheduleProposalReload();
  }
}

export async function execPreviewMcpProposal(
  ctx: McpActionCtx,
  proposalId: string,
  opts?: { keepInboxOpen?: boolean }
) {
  const item = ctx.proposals.find((p) => p.proposal_id === proposalId);
  const targetDoc =
    item && !item.is_pre_document_draft && item.document_id === ctx.activeDocId ? item.document_id : null;
  ctx.setBusy(true);
  try {
    const res = await ctx.api.previewMcpProposal(targetDoc, proposalId);
    ctx.onClearOtherPreviews();
    ctx.setMcpPreview(res);
    if (res.proposed_document && res.preview_kind !== "delete_impact") {
      if (!opts?.keepInboxOpen) ctx.setInboxOpen(false);
      ctx.setActiveTab("canvas");
      ctx.triggerFit();
    }
  } catch (err) {
    ctx.showError(err);
  } finally {
    ctx.setBusy(false);
  }
}

export async function execDecideMcpProposal(ctx: McpActionCtx, proposalId: string, kind: "approve" | "reject") {
  const item = ctx.proposals.find((p) => p.proposal_id === proposalId);
  const activeId = ctx.activeDocId;
  const itemDocId = item?.document_id ?? (kind === "approve" ? ctx.mcpPreview?.document_id : undefined) ?? activeId;
  const targetDoc = item && !item.is_pre_document_draft && itemDocId === activeId && activeId ? activeId : null;
  const expectedRev = itemDocId === activeId ? ctx.latestDocRef.current.revision : (item?.base_revision ?? (kind === "approve" ? ctx.mcpPreview?.base_revision : undefined));

  ctx.setBusy(true);
  try {
    if (kind === "reject") {
      await ctx.api.decideMcpProposal(targetDoc, proposalId, { decision: "reject", expected_document_revision: expectedRev });
      ctx.setMcpPreview((prev) => (prev?.proposal_id === proposalId ? null : prev));
      ctx.onClearDeepLinkProposal?.(proposalId);
      await ctx.refreshProposals();
      ctx.showInfo(`Rejected MCP proposal "${proposalId}".`);
      return;
    }
    const status = item?.status ?? (ctx.mcpPreview?.proposal_id === proposalId ? ctx.mcpPreview.status : undefined);
    if (status !== "approved_by_human") {
      await ctx.api.decideMcpProposal(targetDoc, proposalId, { decision: "mark_approved", expected_document_revision: expectedRev });
    }
    const res = await ctx.api.decideMcpProposal(targetDoc, proposalId, { decision: "approve", expected_document_revision: expectedRev });
    ctx.setMcpPreview(null); ctx.setInboxOpen(false); ctx.setExternalUpdate(null);
    ctx.onClearDeepLinkProposal?.(proposalId);
    const nextId = res.deleted ? (itemDocId === activeId ? undefined : activeId || undefined) : (res.summary?.id ?? res.document?.meta?.id ?? res.document_id ?? (activeId || undefined));
    await ctx.refreshAll(nextId);
    await ctx.refreshProposals();
    ctx.setActiveTab("canvas");
    ctx.showInfo(res.deleted ? `Deleted document via proposal "${proposalId}".` : `Approved & committed proposal "${proposalId}".`);
  } catch (err) {
    if (!ctx.onRevisionConflict?.(err, { source: "mcp_commit", docId: itemDocId || activeId, expectedRevision: expectedRev ?? 0 })) {
      ctx.showError(isAlreadyDecidedProposalError(err) ? new ApiClientError(err.status, err.code, "Proposal was already committed/decided.") : err);
    }
  } finally {
    ctx.setBusy(false);
  }
}
