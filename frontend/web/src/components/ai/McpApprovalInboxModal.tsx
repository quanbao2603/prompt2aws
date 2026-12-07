import React from "react";
import { AlertTriangle, Check, Eye, Inbox, RefreshCw, Trash2, X } from "lucide-react";

import type { McpProposalActor, McpProposalDiffDto, McpProposalSummaryDto } from "../../api/types";

export interface McpApprovalInboxModalProps {
  open: boolean;
  docId: string;
  currentRevision: number;
  proposals: McpProposalSummaryDto[];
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
            <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
              r{currentRevision}
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            <button
              type="button"
              disabled={busy || !docId}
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
          {!docId ? (
            <p className="py-6 text-center text-[var(--p2a-text-muted)]">
              Open a document to review MCP proposals.
            </p>
          ) : proposals.length === 0 ? (
            <p className="py-6 text-center text-[var(--p2a-text-muted)]">
              No pending or recent MCP proposals for this document.
            </p>
          ) : (
            proposals.map((p) => {
              const isExpired =
                p.status === "expired" ||
                (typeof p.expires_at_epoch_secs === "number" && p.expires_at_epoch_secs <= nowSecs);
              const statusLabel = isExpired ? "expired" : p.status;
              const diff = extractDiffCounts(p.diff);
              const staleRev = p.base_revision !== currentRevision;

              return (
                <div
                  key={p.proposal_id}
                  data-testid={`mcp-proposal-row-${p.proposal_id}`}
                  className="p2a-card rounded-lg border p-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="font-mono text-[11px] font-bold">{p.proposal_id}</span>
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
                    </div>
                    <div className="flex items-center gap-2 font-mono text-[10px] text-[var(--p2a-text-muted)]">
                      <span className={staleRev ? "font-semibold text-amber-500" : ""}>
                        base r{p.base_revision} / live r{currentRevision}
                      </span>
                      <span>{formatExpiry(p.expires_at_epoch_secs, isExpired)}</span>
                    </div>
                  </div>

                  {diff.summary ? (
                    <div className="mt-1.5 font-medium text-[var(--p2a-text)]">{diff.summary}</div>
                  ) : null}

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
                      <Eye className="h-3 w-3" /> Preview on Canvas
                    </button>
                    <button
                      type="button"
                      disabled={busy || isExpired}
                      onClick={() => onApprove(p.proposal_id)}
                      className="inline-flex items-center gap-1 rounded bg-emerald-600 px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-emerald-700 disabled:opacity-40"
                    >
                      <Check className="h-3 w-3" /> Approve &amp; Commit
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
