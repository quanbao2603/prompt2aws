import React from "react";

import { ModalShell } from "../modals/ModalShell";
import { IcoAlert, IcoCheck, IcoCode, IcoEye, IcoHistory, IcoRefresh, IcoTrash } from "../SvgIcon";
import type { McpProposalActor, McpProposalDiffDto, McpProposalPreviewDto, McpProposalSummaryDto } from "../../api/types";

export interface McpApprovalInboxModalProps {
  open: boolean;
  docId: string;
  currentRevision: number;
  proposals: McpProposalSummaryDto[];
  selectedPreview?: McpProposalPreviewDto | null;
  highlightedProposalId?: string | null;
  busy: boolean;
  onClose: () => void;
  onRefresh: () => void;
  onPreview: (proposalId: string) => void;
  onApprove: (proposalId: string) => void;
  onReject: (proposalId: string) => void;
}

const KIND_LABELS: Record<string, string> = {
  mcp_delete_request: "delete", delete_impact: "delete",
  mcp_restore_request: "restore", restore_snapshot: "restore",
  drift_sync_proposal: "drift", drift_sync: "drift", long_spec_preview: "long-spec"
};
const formatActor = (a?: McpProposalActor) =>
  !a ? "mcp-agent" : typeof a === "string" ? a : a.mcp_agent?.client ? `mcp-agent:${a.mcp_agent.client}` : a.client ? `mcp-agent:${a.client}` : a.kind ?? "mcp-agent";
const formatKindLabel = (p: McpProposalSummaryDto) =>
  KIND_LABELS[p.kind ?? ""] ?? KIND_LABELS[p.preview_kind ?? ""] ?? (p.proposal_subtype ? `patch:${p.proposal_subtype}` : "patch");

function extractDiffCounts(diff?: McpProposalDiffDto | null) {
  if (!diff) return { added: 0, updated: 0, deleted: 0, summary: "", destructive: false };
  const sum = (k: "added" | "updated" | "deleted", ...lists: Array<string[] | undefined>) =>
    diff[k] ?? lists.reduce((n, l) => n + (l?.length ?? 0), 0);
  const added = sum("added", diff.added_ids, diff.added_nodes, diff.added_containers, diff.added_edges);
  const updated = sum("updated", diff.updated_ids, diff.updated_nodes, diff.moved_nodes, diff.updated_containers, diff.updated_edges);
  const deleted = sum("deleted", diff.deleted_ids, diff.deleted_nodes, diff.deleted_containers, diff.deleted_edges);
  return { added, updated, deleted, summary: diff.patch_summary ?? diff.summary ?? "", destructive: Boolean(diff.has_destructive_deletes || deleted > 0) };
}

function formatExpiry(exp?: number | null, expired = false): string {
  if (!exp) return expired ? "Expired" : "No expiry";
  const label = new Date(exp * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return expired ? `Expired at ${label}` : `Expires ${label}`;
}

const B = "rounded border px-1.5 py-0.5";
const CH = "rounded p2a-bg-ch px-1.5 py-0.5 font-mono p2a-xs";
const BOX = "p2a-card p2a-s1 mt-2 rounded border p-2 p2a-sm";

export const McpApprovalInboxModal: React.FC<McpApprovalInboxModalProps> = ({
  open, docId, currentRevision, proposals, selectedPreview, highlightedProposalId,
  busy, onClose, onRefresh, onPreview, onApprove, onReject
}) => {
  if (!open) return null;
  const nowSecs = Math.floor(Date.now() / 1000);
  return (
    <ModalShell
      open={open} onClose={onClose} ariaLabel="MCP Approval Inbox" closeLabel="Close MCP approval inbox" testId="mcp-inbox-modal"
      icon={<IcoHistory className="h-4 w-4 p2a-aws" />}
      title={<><span>MCP Approval Inbox</span><span className="p2a-navy rounded px-1.5 py-0.5 font-mono p2a-xs font-semibold">{docId ? `${docId} r${currentRevision}` : "workspace"}</span></>}
      headerRight={<button type="button" disabled={busy} onClick={onRefresh} aria-label="Refresh MCP proposals" className="p2a-cbtn"><IcoRefresh className="h-3 w-3" /> Refresh</button>}
    >
      <div className="p2a-s2 flex-1 overflow-y-auto p-4 text-xs">
        {proposals.length === 0 ? (
          <p className="py-6 text-center p2a-muted">No pending or recent MCP proposals in this workspace.</p>
        ) : proposals.map((p) => {
          const isExpired = p.status === "expired" || (typeof p.expires_at_epoch_secs === "number" && p.expires_at_epoch_secs <= nowSecs);
          const statusLabel = isExpired ? "expired" : p.status;
          const diff = extractDiffCounts(p.diff);
          const isActiveDoc = Boolean(docId && p.document_id === docId);
          const staleRev = isActiveDoc && !p.is_pre_document_draft && p.base_revision !== currentRevision;
          const kindLabel = formatKindLabel(p);
          const previewMatch = selectedPreview?.proposal_id === p.proposal_id ? selectedPreview : null;
          const isDelete = kindLabel === "delete";
          const isDrift = kindLabel === "drift";
          const isHighlighted = highlightedProposalId === p.proposal_id;
          const summaryText = diff.summary || p.summary_redacted || "";
          return (
            <div key={p.proposal_id} data-testid={`mcp-proposal-row-${p.proposal_id}`} data-highlighted={isHighlighted ? "true" : undefined} className={`p2a-card rounded-lg border p-3 ${isHighlighted ? "p2a-ring outline-amber-500" : ""}`}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="font-mono p2a-sm font-bold">{p.proposal_id}</span>
                  <span className={`p2a-bdr font-mono p2a-xs ${B}`}>{kindLabel}</span>
                  <span className={`rounded-full border px-2 py-0.5 p2a-xs font-semibold ${isExpired ? "p2a-badge-danger" : statusLabel === "approved_by_human" ? "p2a-badge-success" : "p2a-btn-accent"}`}>{statusLabel}</span>
                  <span className={CH}>{formatActor(p.actor)}</span>
                  {p.is_pre_document_draft ? <span className={`p2a-badge-success p2a-xs font-semibold ${B}`}>New draft</span> : null}
                  {!isActiveDoc ? <span className={CH}>doc:{p.document_id}</span> : null}
                </div>
                <div className="flex items-center gap-2 font-mono p2a-xs p2a-muted">
                  <span className={staleRev ? "font-semibold p2a-twarn" : ""}>{isActiveDoc ? `base r${p.base_revision} / live r${currentRevision}` : `base r${p.base_revision}`}</span>
                  <span>{formatExpiry(p.expires_at_epoch_secs, isExpired)}</span>
                </div>
              </div>
              {summaryText ? <div className="mt-1.5 font-medium p2a-txt">{summaryText}</div> : null}
              {!isDelete && !isDrift ? (
                <div className="mt-1.5 flex flex-wrap items-center gap-1.5 font-mono p2a-xs">
                  <span className={`p2a-badge-success ${B}`}>+{diff.added} added</span>
                  <span className={`p2a-btn-accent ${B}`}>~{diff.updated} updated</span>
                  <span className={`p2a-badge-danger ${B}`}>-{diff.deleted} deleted</span>
                  {diff.destructive ? <span className={`p2a-badge-danger inline-flex items-center gap-1 font-sans ${B}`}><IcoAlert className="h-3 w-3" /> Destructive deletes</span> : null}
                </div>
              ) : null}
              {previewMatch?.delete_impact ? (
                <div className="p2a-badge-danger p2a-s1 mt-2 rounded border p-2 p2a-sm">
                  <div className="font-semibold">Delete impact: {previewMatch.delete_impact.document_title} (r{previewMatch.delete_impact.expected_revision})</div>
                  <div className="font-mono p2a-xs">{previewMatch.delete_impact.page_count} page(s), {previewMatch.delete_impact.container_count} container(s), {previewMatch.delete_impact.node_count} node(s), {previewMatch.delete_impact.edge_count} edge(s)</div>
                </div>
              ) : null}
              {previewMatch?.restore_info ? (
                <div className={BOX}><div className="inline-flex items-center gap-1 font-semibold"><IcoHistory className="h-3 w-3" /> Restore snapshot {previewMatch.restore_info.version_id} (r{previewMatch.restore_info.target_version_revision} -&gt; live r{previewMatch.restore_info.live_revision})</div></div>
              ) : null}
              {previewMatch?.drift_info ? (
                <div className={BOX}>
                  <div className="inline-flex items-center gap-1 font-semibold"><IcoCode className="h-3 w-3" /> Drift {previewMatch.drift_info.direction}: {previewMatch.drift_info.source_rel_path} -&gt; {previewMatch.drift_info.target_rel_path}</div>
                  {previewMatch.drift_info.hcl_preview ? <pre className="max-h-28 overflow-auto rounded p2a-code p-1.5 font-mono p2a-xs text-slate-100">{previewMatch.drift_info.hcl_preview}</pre> : null}
                </div>
              ) : null}
              {isExpired ? <div className="p2a-badge-danger mt-2 rounded border px-2 py-1 p2a-sm">Proposal expired — re-propose from MCP to continue.</div> : null}
              <div className="mt-2 flex flex-wrap items-center gap-1.5">
                <button type="button" disabled={busy} onClick={() => onPreview(p.proposal_id)} className="p2a-cbtn px-2"><IcoEye className="h-3 w-3" /> {isDelete ? "Inspect Impact" : "Preview on Canvas"}</button>
                <button type="button" disabled={busy || isExpired} onClick={() => onApprove(p.proposal_id)} className={`p2a-btn-card p2a-sm font-semibold text-white ${isDelete ? "bg-red-600 hover:bg-red-700" : "p2a-btn-emerald"}`}><IcoCheck className="h-3 w-3" /> {isDelete ? "Confirm Delete" : "Approve & Commit"}</button>
                <button type="button" disabled={busy} onClick={() => onReject(p.proposal_id)} className="p2a-cbtn p2a-terr px-2"><IcoTrash className="h-3 w-3" /> Reject</button>
              </div>
            </div>
          );
        })}
      </div>
    </ModalShell>
  );
};
