import React from "react";

import type { ArchitectureFinding, WorkspaceWaiversResponse } from "../../api/types";
import { IcoSliders, IcoSparkles } from "../SvgIcon";
import {
  formatAutofixCostDelta,
  isOfficialAwsDocUrl,
  isSafeAwsDocUrl,
  resolveDisplaySeverity,
  resolveFindingBadges
} from "./findingPresentation";
import {
  buildFindingAiPatchPrompt,
  createDefaultWaiverDraft,
  createWaiverDraftFromPolicy
} from "./promptPreset";
import type { WaiverDraft } from "./WaiverManagerPanel";

export { isOfficialAwsDocUrl, isSafeAwsDocUrl, resolveDisplaySeverity };

export interface FindingCardProps {
  finding: ArchitectureFinding;
  idx: number;
  autofixBusy: boolean;
  autofixDelta?: number;
  waiversSnap: WorkspaceWaiversResponse | null;
  onPreviewAutofix: (findingId: string) => void;
  onHighlightAffected: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onSetWaiverDraft: (draft: WaiverDraft) => void;
  onSendFindingToAi?: (prompt: string, affectedIds: string[]) => void;
}

export const FindingCard: React.FC<FindingCardProps> = ({
  finding: f,
  idx,
  autofixBusy,
  autofixDelta,
  waiversSnap,
  onPreviewAutofix,
  onHighlightAffected,
  onJumpToCanvas,
  onSetWaiverDraft,
  onSendFindingToAi
}) => {
  const badges = resolveFindingBadges(f);
  const auth = f.authority;
  const isResolved = f.status === "resolved";

  const openOnCanvas = () => {
    onHighlightAffected(f.affected_ids);
    onJumpToCanvas();
  };

  const openWaiverEditor = () => {
    if (!waiversSnap) return;
    const existing = waiversSnap.waivers.find(
      (w) => w.finding_id === f.finding_id || w.waiver_id === f.active_waiver_id
    );
    onSetWaiverDraft(
      existing ? createWaiverDraftFromPolicy(existing) : createDefaultWaiverDraft(f.finding_id)
    );
  };

  return (
    <div data-testid={`finding-card-${f.finding_id}`} className="p2a-card rounded-xl border p-4">
      {/* Zone 1: Scannable Header + Primary Actions */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0 flex-1 space-y-1.5">
          <div className="flex flex-wrap items-center gap-2">
            {badges.severityLabel ? (
              <span
                data-testid={`finding-sev-badge-${f.finding_id}`}
                className={`p2a-tag shrink-0 uppercase ${badges.severityClassName}`}
              >
                {badges.severityLabel}
              </span>
            ) : null}
            <h3 className="min-w-0 text-sm font-semibold leading-snug p2a-txt">{f.title}</h3>
          </div>
          <div className="flex flex-wrap items-center gap-2 p2a-xs">
            <span
              data-testid={`finding-status-badge-${f.finding_id}`}
              title={badges.statusTitle}
              className={`p2a-tag uppercase ${badges.statusClassName}`}
            >
              {badges.statusLabel}
            </span>
            {badges.sourceLabel ? (
              <span data-testid={`finding-source-badge-${f.finding_id}`} className={`p2a-tag uppercase ${badges.sourceClassName}`}>
                {badges.sourceLabel}
              </span>
            ) : null}
            <span aria-hidden="true" className="p2a-muted">·</span>
            <span className="font-semibold uppercase tracking-wide p2a-tinf">
              {badges.pillarLabel}
            </span>
          </div>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          {autofixDelta !== undefined ? (
            <span data-testid={`autofix-cost-delta-${f.finding_id}`} className="p2a-chip border p2a-bdr px-2 font-mono p2a-sm p2a-txt">
              {formatAutofixCostDelta(autofixDelta)}
            </span>
          ) : null}
          {!isResolved && f.autofix_available ? (
            <button
              type="button"
              disabled={autofixBusy}
              data-testid={`preview-fix-${f.finding_id}`}
              onClick={() => onPreviewAutofix(f.finding_id)}
              className="p2a-btn-emerald p2a-sm"
            >
              {autofixBusy ? "Previewing..." : "Preview Fix"}
            </button>
          ) : null}
          {badges.isUnknown && f.affected_ids.length ? (
            <button
              type="button"
              data-testid={`finding-set-posture-${f.finding_id}`}
              onClick={openOnCanvas}
              className="p2a-btn-navy p2a-sm shrink-0"
            >
              <IcoSliders className="h-3 w-3" /> Set Posture
            </button>
          ) : f.affected_ids.length ? (
            <button
              type="button"
              onClick={openOnCanvas}
              className="p2a-btn-accent p2a-ib shrink-0 px-2 py-1 p2a-sm font-medium hover:opacity-90"
            >
              Highlight ({f.affected_ids.length})
            </button>
          ) : null}
          {waiversSnap?.configured && (!isResolved || Boolean(f.active_waiver_id)) ? (
            <button
              type="button"
              data-testid={`finding-waive-btn-${f.finding_id}`}
              onClick={openWaiverEditor}
              className="p2a-btn-card p2a-sm"
            >
              {f.active_waiver_id ? "Edit Waiver" : "Waive"}
            </button>
          ) : null}
          {!isResolved ? (
            <button
              type="button"
              data-testid={`finding-send-ai-btn-${idx}`}
              onClick={() => onSendFindingToAi?.(buildFindingAiPatchPrompt(f), f.affected_ids)}
              className="p2a-cbtn"
            >
              <IcoSparkles className="h-3 w-3 p2a-aws" /> Send to AI Patch
            </button>
          ) : null}
        </div>
      </div>

      {/* Zone 2: Rationale & Remediation */}
      <p className="p2a-sub mt-2.5 max-w-4xl text-xs leading-relaxed">{f.rationale}</p>
      {f.remediation.length ? (
        <div className="mt-3 rounded-lg border p2a-bdr-s p2a-bg-s px-3 py-2 text-xs leading-relaxed">
          <div className="mb-0.5 p2a-xs font-semibold uppercase tracking-wide p2a-muted">
            Remediation
          </div>
          {f.remediation.length === 1 ? (
            <p className="p2a-txt">{f.remediation[0].step}</p>
          ) : (
            <ul className="list-disc space-y-0.5 pl-4 p2a-txt">
              {f.remediation.map((r, rIdx) => (
                <li key={rIdx}>{r.step}</li>
              ))}
            </ul>
          )}
        </div>
      ) : null}

      {/* Zone 3: Technical Reference Footer */}
      <div className="mt-3 flex flex-wrap items-center justify-between gap-2 border-t p2a-bdr-s pt-2.5 p2a-xs">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 font-mono p2a-muted">
          <span>
            <span className="opacity-70">Rule:</span>{" "}
            <span className="p2a-sub">{f.rule_id}</span>
          </span>
          {auth ? (
            <div
              data-testid={`finding-authority-${f.finding_id}`}
              className="flex flex-wrap items-center gap-x-3 gap-y-1"
            >
              {auth.wa_best_practice_id ? (
                <span>
                  <span className="opacity-70">WA:</span>{" "}
                  <span className="p2a-sub">{auth.wa_best_practice_id}</span>
                </span>
              ) : null}
              {auth.security_hub_control_id ? (
                <span>
                  <span className="opacity-70">FSBP:</span>{" "}
                  <span className="p2a-sub">{auth.security_hub_control_id}</span>
                </span>
              ) : null}
              {auth.aws_config_rule_id ? (
                <span>
                  <span className="opacity-70">Config:</span>{" "}
                  <span className="p2a-sub">{auth.aws_config_rule_id}</span>
                </span>
              ) : null}
            </div>
          ) : null}
        </div>
        {auth && badges.docUrl ? (
          <a
            href={badges.docUrl}
            target="_blank"
            rel="noopener noreferrer"
            data-testid={`finding-aws-doc-${f.finding_id}`}
            className="p2a-tinf shrink-0 font-semibold hover:underline"
          >
            AWS Docs ↗
          </a>
        ) : null}
      </div>
    </div>
  );
};
