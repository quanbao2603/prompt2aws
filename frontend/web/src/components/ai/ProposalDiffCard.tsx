import React from "react";

import { IcoAlert } from "../SvgIcon";

import type { AiProposalDto } from "../../api/types";

export interface ProposalDiffCardProps {
  proposal: AiProposalDto;
  visualPreviewActive: boolean;
  activePreviewPageId?: string;
  busy: boolean;
  onSelectPreviewPage?: (pageId: string) => void;
  onToggleVisualPreview?: (show: boolean) => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
}

const SpecCoverageSummary = React.lazy(() => import("./SpecCoverageSummary"));

export const ProposalDiffCard: React.FC<ProposalDiffCardProps> = ({
  proposal, visualPreviewActive, activePreviewPageId, busy,
  onSelectPreviewPage, onToggleVisualPreview, onApproveCommit, onDiscardProposal
}) => {
  const canCommit = proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval";
  const previewLayout = proposal.page_layouts?.[0] ?? proposal.preview_layout ?? proposal.layout_preview ?? null;
  const isEmptyLayout = Boolean(
    previewLayout &&
      Object.keys(previewLayout.nodes ?? {}).length === 0 &&
      Object.keys(previewLayout.containers ?? {}).length === 0
  );
  const showSpecSummary = Boolean(proposal.coverage_report || (proposal.page_layouts?.length ?? 0) > 1 || proposal.blueprint?.unknown_services?.length);
  const diff = proposal.diff ?? null;
  const diffSummary = diff?.patch_summary ?? diff?.summary ?? "";
  const diffBullets = diff?.bullet_lines ?? [];
  const counts: Array<[number | undefined, string, string]> = diff
    ? [
        [diff.added_nodes?.length, "p2a-badge-success", `+${diff.added_nodes?.length} nodes`],
        [diff.updated_nodes?.length, "p2a-btn-accent", `~${diff.updated_nodes?.length} nodes`],
        [diff.deleted_nodes?.length, "p2a-badge-danger", `-${diff.deleted_nodes?.length} nodes`],
        [diff.added_containers?.length, "p2a-badge-success", `+${diff.added_containers?.length} containers`],
        [diff.added_edges?.length, "p2a-inf", `+${diff.added_edges?.length} edges`]
      ]
    : [];
  const hasAnyDiff =
    (diff?.affected_elements ?? 0) > 0 ||
    diffBullets.length > 0 ||
    counts.some(([n]) => Boolean(n)) ||
    Boolean(
      diff?.updated_containers?.length ||
        diff?.deleted_containers?.length ||
        diff?.moved_nodes?.length ||
        diff?.updated_edges?.length ||
        diff?.deleted_edges?.length
    );
  const isEmptyNoOp = Boolean(canCommit && ((diff?.affected_elements === 0 && !hasAnyDiff) || isEmptyLayout));

  return (
    <div data-testid="ai-proposal-card" className="p2a-card flex flex-col rounded-xl border p-3">
      <div className="flex items-center justify-between gap-2 border-b p2a-bdr-s pb-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <span className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 p2a-xs font-bold ${canCommit ? "p2a-badge-success" : "p2a-badge-danger"}`}>
            {proposal.status}
          </span>
          {proposal.resolved_intent ? (
            <span
              data-testid="proposal-intent-badge"
              className={`rounded-full border px-2 py-0.5 p2a-xs font-semibold ${proposal.resolved_intent === "generate" ? "p2a-ind" : "p2a-inf"}`}
            >
              {proposal.resolved_intent === "generate" ? "New Canvas" : "Patch Canvas"}
            </span>
          ) : null}
        </div>
        <span className="font-mono p2a-xs p2a-muted">{proposal.provenance.provider_id} · {proposal.rounds_used}r</span>
      </div>

      {diff ? (
        <div className="p2a-s2 mt-2.5">
          {diffSummary ? <div className="p2a-sm font-semibold p2a-txt">{diffSummary}</div> : null}
          {counts.some(([n]) => n) ? (
            <div className="flex flex-wrap gap-1 font-mono p2a-xs">
              {counts.map(([n, cls, lbl], idx) =>
                n ? <span key={idx} className={`rounded-md border px-1.5 py-0.5 font-medium ${cls}`}>{lbl}</span> : null
              )}
            </div>
          ) : null}
          {diff.has_destructive_deletes ? (
            <div className="p2a-badge-danger flex items-center gap-1.5 rounded-lg border px-2 py-1 p2a-sm font-medium">
              <IcoAlert className="h-3.5 w-3.5 shrink-0" /> Destructive deletes.
            </div>
          ) : null}
          {diffBullets.length > 0 ? (
            <ul className="p2a-s1 max-h-36 overflow-y-auto rounded-lg border p2a-bdr p2a-code p-2 font-mono p2a-xs text-slate-100">
              {diffBullets.map((line, i) => {
                const t = line.trim().toLowerCase();
                return <li key={i} className={t.startsWith("+") || t.includes("add") ? "p2a-tok" : t.startsWith("-") || t.includes("delete") ? "p2a-terr" : "p2a-twarn"}>{line}</li>;
              })}
            </ul>
          ) : null}
        </div>
      ) : null}

      {proposal.traces?.length ? (
        <div className="mt-2 flex flex-wrap gap-1 p2a-xs">
          {proposal.traces.map((tr, i) => (
            <span key={`${tr.round}-${i}`} className="rounded p2a-bg-ch px-1.5 py-0.5 font-mono p2a-sub">
              R{tr.round}: {tr.error_count ?? 0} err{tr.status ? ` (${tr.status})` : ""}
            </span>
          ))}
        </div>
      ) : null}

      {proposal.validation?.issues.length ? (
        <div className="p2a-s1 mt-2">
          <div className="p2a-xs font-semibold uppercase p2a-muted">Validation ({proposal.validation.issues.length})</div>
          {proposal.validation.issues.slice(0, 6).map((iss, i) => (
            <div key={i} className={`rounded-md border px-2 py-1 p2a-xs ${iss.severity === "error" ? "p2a-badge-danger" : "p2a-btn-accent"}`}>
              <span className="font-mono font-bold">{iss.code}</span>: {iss.message}
            </div>
          ))}
        </div>
      ) : null}

      {showSpecSummary ? (
        <React.Suspense fallback={null}>
          <SpecCoverageSummary coverage={proposal.coverage_report} blueprint={proposal.blueprint} pageLayouts={proposal.page_layouts} activePreviewPageId={activePreviewPageId} onSelectPreviewPage={onSelectPreviewPage} />
        </React.Suspense>
      ) : null}

      {isEmptyNoOp ? (
        <div data-testid="ai-empty-proposal-warning" className="p2a-btn-accent mt-2.5 rounded-lg border px-2 py-1.5 p2a-xs font-medium">
          AI returned 0 diagram changes (empty preview). Discard and retry, or switch mode/model.
        </div>
      ) : null}

      {previewLayout && !isEmptyLayout && !isEmptyNoOp && onToggleVisualPreview ? (
        <button type="button" data-testid="toggle-visual-preview" onClick={() => onToggleVisualPreview(!visualPreviewActive)} className={`mt-2.5 flex w-full items-center justify-center gap-1.5 rounded-lg border px-2.5 py-1.5 p2a-sm font-semibold ${visualPreviewActive ? "p2a-badge-success" : "p2a-card p2a-sub"}`}>
          Visual Preview on Canvas: {visualPreviewActive ? "ON" : "OFF"}
        </button>
      ) : null}

      <div className="mt-2.5 flex gap-1.5 pt-0.5">
        <button type="button" disabled={!canCommit || isEmptyNoOp || busy} onClick={onApproveCommit} className="p2a-btn-emerald flex-1 justify-center py-1.5">
          Approve &amp; Commit
        </button>
        <button type="button" disabled={busy} onClick={onDiscardProposal} className="p2a-card rounded-lg border px-3 py-1.5 text-xs font-medium p2a-sub disabled:opacity-40">
          Discard
        </button>
      </div>
    </div>
  );
};
