import React from "react";
import { AlertTriangle, Check, Eye, FileCode2, History, Inbox, RefreshCw, Trash2, X } from "lucide-react";

import type {
  McpProposalActor,
  McpProposalDiffDto,
  McpProposalPreviewDto,
  McpProposalSummaryDto
} from "../../api/types";

export interface McpApprovalInboxModalProps {
  open: boolean;
  docId: string;
  currentRevision: number;
  proposals: McpProposalSummaryDto[];
  selectedPreview?: McpProposalPreviewDto | null;
  busy: boolean;
  onClose: () => void;
  onRefresh: () => void;
  onPreview: (proposalId: string) => void;
  onApprove: (proposalId: string) => void;
  onReject: (proposalId: string) => void;
}

function formatActor(actor?: McpProposalActor): string {
  if (!actor) return "mcp-agent";
  if (typeof actor === "string") return actor;
  if (actor.mcp_agent?.client) return `mcp-agent:${actor.mcp_agent.client}`;
  if (actor.client) return `mcp-agent:${actor.client}`;
  return actor.kind ?? "mcp-agent";
}

function formatKindLabel(p: McpProposalSummaryDto): string {
  if (p.kind === "mcp_delete_request" || p.preview_kind === "delete_impact") return "delete";
  if (p.kind === "mcp_restore_request" || p.preview_kind === "restore_snapshot") return "restore";
  if (p.kind === "drift_sync_proposal" || p.preview_kind === "drift_sync") return "drift";
  if (p.kind === "long_spec_preview") return "long-spec";
  return p.proposal_subtype ? `patch:${p.proposal_subtype}` : "patch";
}

function extractDiffCounts(diff?: McpProposalDiffDto | null) {
  if (!diff) return { added: 0, updated: 0, deleted: 0, summary: "", destructive: false };
  const added = diff.added ?? (diff.added_ids?.length ?? (diff.added_nodes?.length ?? 0) + (diff.added_containers?.length ?? 0) + (diff.added_edges?.length ?? 0));
  const updated = diff.updated ?? (diff.updated_ids?.length ?? (diff.updated_nodes?.length ?? 0) + (diff.moved_nodes?.length ?? 0) + (diff.updated_containers?.length ?? 0) + (diff.updated_edges?.length ?? 0));
  const deleted = diff.deleted ?? (diff.deleted_ids?.length ?? (diff.deleted_nodes?.length ?? 0) + (diff.deleted_containers?.length ?? 0) + (diff.deleted_edges?.length ?? 0));
  return { added, updated, deleted, summary: diff.patch_summary ?? diff.summary ?? "", destructive: Boolean(diff.has_destructive_deletes || deleted > 0) };
}

function formatExpiry(exp?: number | null, expired = false): string {
  if (!exp) return expired ? "Expired" : "No expiry";
  const label = new Date(exp * 1000).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return expired ? `Expired at ${label}` : `Expires ${label}`;
}

export const McpApprovalInboxModal: React.FC<McpApprovalInboxModalProps> = ({
  open,
  docId,
  currentRevision,
  proposals,
  selectedPreview,
  busy,
  onClose,
  onRefresh,
  onPreview,
  onApprove,
  onReject
}) => {
  if (!open) return null;

  const nowSecs = Math.floor(Date.now() / 1000);

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="MCP Approval Inbox"
      data-testid="mcp-inbox-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/55 p-4"
    >
      <div className="p2a-panel flex max-h-[82vh] w-full max-w-2xl flex-col rounded-xl border shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-4 py-3">
          <div className="flex items-center gap-2 font-bold">
            <Inbox className="h-4 w-4 text-[#FF9900]" />
            <span>MCP Approval Inbox</span>
            {docId ? (
              <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
                {docId} r{currentRevision}
              </span>
            ) : (
              <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
                workspace
              </span>
            )}
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={busy}
              onClick={onRefresh}
              aria-label="Refresh MCP proposals"
              className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium disabled:opacity-40"
            >
              <RefreshCw className="h-3 w-3" /> Refresh
            </button>
            <button
              type="button"
              onClick={onClose}
              aria-label="Close MCP approval inbox"
              className="rounded p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        </div>

        <div className="flex-1 space-y-2.5 overflow-y-auto p-4 text-xs">
          {proposals.length === 0 ? (
            <p className="py-6 text-center text-[var(--p2a-text-muted)]">
              No pending or recent MCP proposals in this workspace.
            </p>
          ) : (
            proposals.map((p) => {
              const isExpired =
                p.status === "expired" ||
                (typeof p.expires_at_epoch_secs === "number" && p.expires_at_epoch_secs <= nowSecs);
              const statusLabel = isExpired ? "expired" : p.status;
              const diff = extractDiffCounts(p.diff);
              const isActiveDoc = Boolean(docId && p.document_id === docId);
              const staleRev = isActiveDoc && !p.is_pre_document_draft && p.base_revision !== currentRevision;
              const kindLabel = formatKindLabel(p);
              const previewMatch = selectedPreview?.proposal_id === p.proposal_id ? selectedPreview : null;
              const isDelete = kindLabel === "delete";
              const isDrift = kindLabel === "drift";
              const summaryText = diff.summary || p.summary_redacted || "";

              return (
                <div
                  key={p.proposal_id}
                  data-testid={`mcp-proposal-row-${p.proposal_id}`}
                  className="p2a-card rounded-lg border p-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-mono text-[11px] font-bold">{p.proposal_id}</span>
                      <span className="rounded border border-[var(--p2a-border)] px-1.5 py-0.5 font-mono text-[10px]">
                        {kindLabel}
                      </span>
                      <span
                        className={`rounded-full border px-2 py-0.5 text-[10px] font-semibold ${
                          isExpired
                            ? "p2a-badge-danger"
                            : statusLabel === "approved_by_human"
                              ? "p2a-badge-success"
                              : "p2a-btn-accent"
                        }`}
                      >
                        {statusLabel}
                      </span>
                      <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px]">
                        {formatActor(p.actor)}
                      </span>
                      {p.is_pre_document_draft ? (
                        <span className="p2a-badge-success rounded border px-1.5 py-0.5 text-[10px] font-semibold">
                          New draft
                        </span>
                      ) : null}
                      {!isActiveDoc ? (
                        <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px]">
                          doc:{p.document_id}
                        </span>
                      ) : null}
                    </div>
                    <div className="flex items-center gap-2 font-mono text-[10px] text-[var(--p2a-text-muted)]">
                      <span className={staleRev ? "font-semibold text-amber-500" : ""}>
                        {isActiveDoc ? `base r${p.base_revision} / live r${currentRevision}` : `base r${p.base_revision}`}
                      </span>
                      <span>{formatExpiry(p.expires_at_epoch_secs, isExpired)}</span>
                    </div>
                  </div>

                  {summaryText ? (
                    <div className="mt-1.5 font-medium text-[var(--p2a-text)]">{summaryText}</div>
                  ) : null}

                  {!isDelete && !isDrift ? (
                    <div className="mt-1.5 flex flex-wrap items-center gap-1.5 font-mono text-[10px]">
                      <span className="p2a-badge-success rounded border px-1.5 py-0.5">+{diff.added} added</span>
                      <span className="p2a-btn-accent rounded border px-1.5 py-0.5">~{diff.updated} updated</span>
                      <span className="p2a-badge-danger rounded border px-1.5 py-0.5">-{diff.deleted} deleted</span>
                      {diff.destructive ? (
                        <span className="p2a-badge-danger inline-flex items-center gap-1 rounded border px-1.5 py-0.5 font-sans">
                          <AlertTriangle className="h-3 w-3" /> Destructive deletes
                        </span>
                      ) : null}
                    </div>
                  ) : null}

                  {previewMatch?.delete_impact ? (
                    <div className="p2a-badge-danger mt-2 space-y-1 rounded border p-2 text-[11px]">
                      <div className="font-semibold">
                        Delete impact: {previewMatch.delete_impact.document_title} (r{previewMatch.delete_impact.expected_revision})
                      </div>
                      <div className="font-mono text-[10px]">
                        {previewMatch.delete_impact.page_count} page(s), {previewMatch.delete_impact.container_count} container(s),{" "}
                        {previewMatch.delete_impact.node_count} node(s), {previewMatch.delete_impact.edge_count} edge(s)
                      </div>
                    </div>
                  ) : null}

                  {previewMatch?.restore_info ? (
                    <div className="p2a-card mt-2 space-y-1 rounded border p-2 text-[11px]">
                      <div className="inline-flex items-center gap-1 font-semibold">
                        <History className="h-3 w-3" /> Restore snapshot {previewMatch.restore_info.version_id} (r{previewMatch.restore_info.target_version_revision} -&gt; live r{previewMatch.restore_info.live_revision})
                      </div>
                    </div>
                  ) : null}

                  {previewMatch?.drift_info ? (
                    <div className="p2a-card mt-2 space-y-1 rounded border p-2 text-[11px]">
                      <div className="inline-flex items-center gap-1 font-semibold">
                        <FileCode2 className="h-3 w-3" /> Drift {previewMatch.drift_info.direction}: {previewMatch.drift_info.source_rel_path} -&gt; {previewMatch.drift_info.target_rel_path}
                      </div>
                      {previewMatch.drift_info.hcl_preview ? (
                        <pre className="max-h-28 overflow-auto rounded bg-slate-950/70 p-1.5 font-mono text-[10px] text-slate-100">
                          {previewMatch.drift_info.hcl_preview}
                        </pre>
                      ) : null}
                    </div>
                  ) : null}

                  {isExpired ? (
                    <div className="p2a-badge-danger mt-2 rounded border px-2 py-1 text-[11px]">
                      Proposal expired — approval is disabled. Re-propose from MCP to continue.
                    </div>
                  ) : null}

                  <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => onPreview(p.proposal_id)}
                      className="p2a-card inline-flex items-center gap-1 rounded border px-2.5 py-1 text-[11px] font-medium hover:border-[var(--p2a-border-strong)] disabled:opacity-40"
                    >
                      <Eye className="h-3 w-3" /> {isDelete ? "Inspect Impact" : "Preview on Canvas"}
                    </button>
                    <button
                      type="button"
                      disabled={busy || isExpired}
                      onClick={() => onApprove(p.proposal_id)}
                      className={`inline-flex items-center gap-1 rounded px-2.5 py-1 text-[11px] font-semibold text-white disabled:opacity-40 ${
                        isDelete ? "bg-rose-600 hover:bg-rose-700" : "bg-emerald-600 hover:bg-emerald-700"
                      }`}
                    >
                      <Check className="h-3 w-3" /> {isDelete ? "Confirm Delete" : "Approve & Commit"}
                    </button>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => onReject(p.proposal_id)}
                      className="p2a-card inline-flex items-center gap-1 rounded border px-2.5 py-1 text-[11px] font-medium text-rose-500 hover:border-rose-400 disabled:opacity-40"
                    >
                      <Trash2 className="h-3 w-3" /> Reject
                    </button>
                  </div>
                </div>
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
