import React from "react";
import { AlertTriangle, RefreshCw, Sparkles, X } from "lucide-react";

import type { ConflictContext, ConflictSource } from "../hooks/useConflictRecovery";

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
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="conflict-modal-title"
      data-testid="conflict-resolution-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4"
    >
      <div className="p2a-panel flex w-full max-w-lg flex-col rounded-xl border shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-4 py-3">
          <div className="flex items-center gap-2 font-bold text-amber-500">
            <AlertTriangle className="h-4 w-4 shrink-0" />
            <h2 id="conflict-modal-title" className="text-sm font-bold text-[var(--p2a-text)]">
              Revision Conflict Detected
            </h2>
          </div>
          <button
            type="button"
            disabled={busy}
            onClick={onDismiss}
            aria-label="Close conflict resolution dialog"
            className="rounded p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)] disabled:opacity-40"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 px-4 py-3 text-xs">
          <p className="text-[var(--p2a-text-secondary)]">
            Another edit updated this document before your change was committed. Reload the latest
            canvas before retrying, or dismiss this dialog to keep inspecting your current view.
          </p>

          <div className="p2a-card space-y-1.5 rounded-lg border p-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="font-semibold text-[var(--p2a-text)]">
                Source: {SOURCE_LABELS[conflict.source]}
              </span>
              <div className="flex items-center gap-1.5">
                <span className="rounded bg-amber-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-amber-400">
                  {conflict.code}
                </span>
                {typeof conflict.expectedRevision === "number" ? (
                  <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
                    expected r{conflict.expectedRevision}
                  </span>
                ) : null}
              </div>
            </div>
            <div className="text-[11px] text-[var(--p2a-text-muted)] break-words">
              {conflict.serverMessage}
            </div>
          </div>

          {conflict.imageLostOnRetry ? (
            <div
              role="status"
              data-testid="conflict-image-warning"
              className="rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-[11px] text-amber-300"
            >
              Warning: the attached reference image is unavailable in memory and will be omitted if
              you re-run the AI prompt.
            </div>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-[var(--p2a-border)] px-4 py-3 text-xs">
          <button
            type="button"
            disabled={busy}
            onClick={onDismiss}
            className="p2a-card rounded-lg border px-3 py-1.5 font-medium hover:bg-[var(--p2a-surface-hover)] disabled:opacity-40"
          >
            Dismiss &amp; Keep Inspecting
          </button>

          <button
            type="button"
            disabled={busy}
            onClick={() => void onReloadLatest()}
            className="inline-flex items-center gap-1.5 rounded-lg bg-slate-700 px-3 py-1.5 font-semibold text-white hover:bg-slate-600 disabled:opacity-40"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            Reload Latest Canvas
          </button>

          {canRerunAi ? (
            <button
              type="button"
              disabled={busy}
              onClick={() => void onReloadAndRerunAi()}
              className="inline-flex items-center gap-1.5 rounded-lg bg-[#FF9900] px-3 py-1.5 font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-40"
            >
              <Sparkles className="h-3.5 w-3.5" />
              Reload &amp; Re-run AI Prompt
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
};
