import React from "react";
import { AlertTriangle, CheckCircle2, Eye, EyeOff, XCircle } from "lucide-react";

import type { AiProposalDto } from "../../api/types";

interface ProposalDiffCardProps {
  proposal: AiProposalDto;
  visualPreviewActive: boolean;
  busy: boolean;
  onToggleVisualPreview?: (show: boolean) => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
}

export const ProposalDiffCard: React.FC<ProposalDiffCardProps> = ({
  proposal,
  visualPreviewActive,
  busy,
  onToggleVisualPreview,
  onApproveCommit,
  onDiscardProposal
}) => {
  const canCommit =
    proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval";
  const hasPreviewLayout = Boolean(proposal.preview_layout ?? proposal.layout_preview);
  const diff = proposal.diff ?? null;
  const diffSummary = diff?.patch_summary ?? diff?.summary ?? "";
  const diffBullets = diff?.bullet_lines ?? [];

  return (
    <div
      data-testid="ai-proposal-card"
      className="p2a-card flex flex-col rounded-xl border p-3 shadow-xs"
    >
      <div className="flex items-center justify-between gap-2 border-b border-[var(--p2a-border-subtle)] pb-2">
        <span
          className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-bold ${
            canCommit ? "p2a-badge-success" : "p2a-badge-danger"
          }`}
        >
          {canCommit ? <CheckCircle2 className="h-3 w-3" /> : <XCircle className="h-3 w-3" />}
          {proposal.status}
        </span>
        <span className="font-mono text-[10px] text-[var(--p2a-text-muted)]">
          {proposal.provenance.provider_id} · {proposal.rounds_used}r
        </span>
      </div>

      {diff ? (
        <div className="mt-2.5 space-y-2">
          {diffSummary ? (
            <div className="text-[11px] font-semibold text-[var(--p2a-text)]">{diffSummary}</div>
          ) : null}

          {diff.added_nodes?.length ||
          diff.updated_nodes?.length ||
          diff.deleted_nodes?.length ||
          diff.added_containers?.length ||
          diff.added_edges?.length ? (
            <div className="flex flex-wrap gap-1 font-mono text-[10px]">
              {diff.added_nodes?.length ? (
                <span className="p2a-badge-success rounded-md border px-1.5 py-0.5 font-medium">
                  +{diff.added_nodes.length} nodes
                </span>
              ) : null}
              {diff.updated_nodes?.length ? (
                <span className="p2a-btn-accent rounded-md border px-1.5 py-0.5 font-medium">
                  ~{diff.updated_nodes.length} nodes
                </span>
              ) : null}
              {diff.deleted_nodes?.length ? (
                <span className="p2a-badge-danger rounded-md border px-1.5 py-0.5 font-medium">
                  -{diff.deleted_nodes.length} nodes
                </span>
              ) : null}
              {diff.added_containers?.length ? (
                <span className="p2a-badge-success rounded-md border px-1.5 py-0.5 font-medium">
                  +{diff.added_containers.length} containers
                </span>
              ) : null}
              {diff.added_edges?.length ? (
                <span className="rounded-md border border-[var(--p2a-info-border)] bg-[var(--p2a-info-bg)] px-1.5 py-0.5 font-medium text-[var(--p2a-info-text)]">
                  +{diff.added_edges.length} edges
                </span>
              ) : null}
            </div>
          ) : null}

          {diff.has_destructive_deletes ? (
            <div className="p2a-badge-danger flex items-center gap-1.5 rounded-lg border px-2 py-1.5 text-[11px] font-medium">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              Contains destructive deletes — review carefully.
            </div>
          ) : null}

          {diffBullets.length > 0 ? (
            <ul className="max-h-36 space-y-0.5 overflow-y-auto rounded-lg border border-slate-800 bg-[var(--p2a-code-bg)] p-2 font-mono text-[10px] text-slate-200">
              {diffBullets.map((line, i) => {
                const trimmed = line.trim();
                const color =
                  trimmed.startsWith("+") || trimmed.toLowerCase().includes("add")
                    ? "text-emerald-400"
                    : trimmed.startsWith("-") || trimmed.toLowerCase().includes("delete")
                      ? "text-rose-400"
                      : "text-amber-300";
                return (
                  <li key={i} className={color}>
                    {line}
                  </li>
                );
              })}
            </ul>
          ) : null}
        </div>
      ) : null}

      {proposal.traces && proposal.traces.length > 0 ? (
        <div className="mt-2 flex flex-wrap gap-1 text-[10px]">
          {proposal.traces.map((tr, i) => (
            <span
              key={`${tr.round}-${i}`}
              className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[var(--p2a-text-secondary)]"
            >
              R{tr.round}: {tr.error_count ?? 0} err
              {tr.status ? ` (${tr.status})` : ""}
            </span>
          ))}
        </div>
      ) : null}

      {proposal.validation && proposal.validation.issues.length > 0 ? (
        <div className="mt-2.5 space-y-1">
          <div className="text-[10px] font-semibold tracking-wider text-[var(--p2a-text-muted)] uppercase">
            Validation ({proposal.validation.issues.length})
          </div>
          {proposal.validation.issues.slice(0, 6).map((iss, i) => (
            <div
              key={i}
              className={`rounded-md border px-2 py-1 text-[10px] ${
                iss.severity === "error" ? "p2a-badge-danger" : "p2a-btn-accent"
              }`}
            >
              <span className="font-mono font-bold">{iss.code}</span>: {iss.message}
            </div>
          ))}
        </div>
      ) : null}

      {hasPreviewLayout && onToggleVisualPreview ? (
        <button
          type="button"
          data-testid="toggle-visual-preview"
          onClick={() => onToggleVisualPreview(!visualPreviewActive)}
          className={`mt-2.5 flex w-full items-center justify-center gap-1.5 rounded-lg border px-2.5 py-1.5 text-[11px] font-semibold transition ${
            visualPreviewActive
              ? "p2a-badge-success"
              : "p2a-card text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
          }`}
        >
          {visualPreviewActive ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
          Visual Preview on Canvas: {visualPreviewActive ? "ON" : "OFF"}
        </button>
      ) : null}

      <div className="mt-2.5 flex gap-1.5 pt-0.5">
        <button
          type="button"
          disabled={!canCommit || busy}
          onClick={onApproveCommit}
          className="flex-1 rounded-lg bg-emerald-600 py-1.5 text-xs font-semibold text-white shadow-xs transition hover:bg-emerald-500 disabled:cursor-not-allowed disabled:opacity-40"
        >
          Approve &amp; Commit
        </button>
        <button
          type="button"
          disabled={busy}
          onClick={onDiscardProposal}
          className="p2a-card rounded-lg border px-3 py-1.5 text-xs font-medium text-[var(--p2a-text-secondary)] transition hover:bg-[var(--p2a-surface-hover)] disabled:opacity-40"
        >
          Discard
        </button>
      </div>
    </div>
  );
};
