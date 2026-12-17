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
    <div data-testid={`finding-card-${f.finding_id}`} className="p2a-card rounded border p-3">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="p2a-s1 min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="p2a-chip font-mono">{f.rule_id}</span>
            <span className="rounded p2a-inf px-1.5 py-0.5 p2a-xs font-semibold uppercase p2a-tinf">
              {badges.pillarLabel}
            </span>
            {badges.severityLabel ? (
              <span
                data-testid={`finding-sev-badge-${f.finding_id}`}
                className={`p2a-tag uppercase ${badges.severityClassName}`}
              >
                {badges.severityLabel}
              </span>
            ) : null}
            <span
              data-testid={`finding-status-badge-${f.finding_id}`}
              title={badges.statusTitle}
              className={badges.statusClassName}
            >
              {badges.statusLabel}
            </span>
          </div>
          {auth ? (
            <div data-testid={`finding-authority-${f.finding_id}`} className="flex flex-wrap items-center gap-1 pt-0.5">
              {auth.wa_best_practice_id ? (
                <span className="p2a-chip border p2a-bdr font-mono">WA: {auth.wa_best_practice_id}</span>
              ) : null}
              {auth.security_hub_control_id ? (
                <span className="p2a-chip border p2a-bdr font-mono">FSBP: {auth.security_hub_control_id}</span>
              ) : null}
              {auth.aws_config_rule_id ? (
                <span className="p2a-chip border p2a-bdr font-mono">Config: {auth.aws_config_rule_id}</span>
              ) : null}
              {badges.docUrl ? (
                <a
                  href={badges.docUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                  data-testid={`finding-aws-doc-${f.finding_id}`}
                  className="p2a-tag p2a-inf hover:underline"
                >
                  AWS Docs ↗
                </a>
              ) : null}
            </div>
          ) : null}
          <h3 className="text-xs font-bold">{f.title}</h3>
          <p className="p2a-sub text-xs">{f.rationale}</p>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          {autofixDelta !== undefined ? (
            <span data-testid={`autofix-cost-delta-${f.finding_id}`} className="p2a-chip border p2a-bdr px-2 font-mono p2a-sm p2a-txt">
              {formatAutofixCostDelta(autofixDelta)}
            </span>
          ) : null}
          {f.autofix_available ? (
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
          {waiversSnap?.configured ? (
            <button
              type="button"
              data-testid={`finding-waive-btn-${f.finding_id}`}
              onClick={openWaiverEditor}
              className="p2a-btn-card p2a-sm"
            >
              {f.active_waiver_id ? "Edit Waiver" : "Waive"}
            </button>
          ) : null}
          <button
            type="button"
            data-testid={`finding-send-ai-btn-${idx}`}
            onClick={() => onSendFindingToAi?.(buildFindingAiPatchPrompt(f), f.affected_ids)}
            className="p2a-cbtn"
          >
            <IcoSparkles className="h-3 w-3 p2a-aws" /> Send to AI Patch
          </button>
        </div>
      </div>
      {f.remediation.length ? (
        <div className="p2a-sub mt-2 rounded p2a-bg-s px-2 py-1.5 p2a-sm">
          <span className="font-semibold">Remediation: </span>
          {f.remediation.map((r) => r.step).join(" | ")}
        </div>
      ) : null}
    </div>
  );
};
