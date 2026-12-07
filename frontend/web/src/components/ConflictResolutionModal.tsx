import React from "react";

import type { ConflictContext, ConflictSource } from "../hooks/useConflictRecovery";
import { ModalShell } from "./ModalShell";
import { IcoAlert, IcoRefresh, IcoSparkles } from "./SvgIcon";

export interface ConflictResolutionModalProps {
  conflict: ConflictContext | null;
  busy?: boolean;
  onReloadLatest: () => void | Promise<void>;
  onReloadAndRerunAi: () => void | Promise<void>;
  onDismiss: () => void;
}

const SOURCE_LABELS: Record<ConflictSource, string> = {
  ai_commit: "AI Proposal Commit",
  canvas_mutation: "Canvas Edit",
  mcp_commit: "MCP Proposal Commit",
  version_restore: "Version Restore",
  page_mutation: "Page / Document Mutation"
};

export const ConflictResolutionModal: React.FC<ConflictResolutionModalProps> = ({
  conflict,
  busy = false,
  onReloadLatest,
  onReloadAndRerunAi,
  onDismiss
}) => {
  if (!conflict) return null;

  const canRerunAi = conflict.source === "ai_commit" && Boolean(conflict.retryAiInput);

  return (
    <ModalShell
      open
      onClose={busy ? () => undefined : onDismiss}
      ariaLabel="Revision Conflict Detected"
      closeLabel="Close conflict resolution dialog"
      testId="conflict-resolution-modal"
      maxWidth="max-w-lg"
      icon={<IcoAlert className="h-4 w-4 shrink-0 text-amber-500" />}
      title={<h2 id="conflict-modal-title" className="text-sm font-bold p2a-txt">Revision Conflict Detected</h2>}
      footer={
        <>
          <button type="button" disabled={busy} onClick={onDismiss} className="p2a-btn-card px-3 py-1.5">
            Dismiss &amp; Keep Inspecting
          </button>
          <button type="button" disabled={busy} onClick={() => void onReloadLatest()} className="p2a-btn-navy px-3 py-1.5">
            <IcoRefresh className="h-3.5 w-3.5" />
            Reload Latest Canvas
          </button>
          {canRerunAi ? (
            <button type="button" disabled={busy} onClick={() => void onReloadAndRerunAi()} className="p2a-btn-amber px-3 py-1.5">
              <IcoSparkles className="h-3.5 w-3.5" />
              Reload &amp; Re-run AI Prompt
            </button>
          ) : null}
        </>
      }
    >
      <div className="p2a-s3 px-4 py-3 text-xs">
          <p className="p2a-sub">
            Another edit updated this document before your change was committed. Reload the latest
            canvas before retrying, or dismiss this dialog to keep inspecting your current view.
          </p>

          <div className="p2a-card p2a-s1 rounded-lg border p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-semibold p2a-txt">
                Source: {SOURCE_LABELS[conflict.source]}
              </span>
              <div className="flex items-center gap-1.5">
                <span className="p2a-btn-accent rounded border px-1.5 py-0.5 font-mono p2a-xs font-semibold">
                  {conflict.code}
                </span>
                {typeof conflict.expectedRevision === "number" ? (
                  <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono p2a-xs font-semibold text-white">
                    expected r{conflict.expectedRevision}
                  </span>
                ) : null}
              </div>
            </div>
            <div className="p2a-sm p2a-muted break-words">
              {conflict.serverMessage}
            </div>
          </div>

          {conflict.imageLostOnRetry ? (
            <div
              role="status"
              data-testid="conflict-image-warning"
              className="p2a-btn-accent rounded-lg border px-3 py-2 p2a-sm"
            >
              Warning: the attached reference image is unavailable in memory and will be omitted if
              you re-run the AI prompt.
            </div>
          ) : null}
      </div>
    </ModalShell>
  );
};
