import React, { useState } from "react";
import { History, RotateCcw, X } from "lucide-react";

import type { VersionSummary } from "../api/types";

interface VersionHistoryModalProps {
  open: boolean;
  versions: VersionSummary[];
  currentRevision: number;
  busy: boolean;
  onClose: () => void;
  onRestore: (versionId: string) => void;
}

export const VersionHistoryModal: React.FC<VersionHistoryModalProps> = ({
  open,
  versions,
  currentRevision,
  busy,
  onClose,
  onRestore
}) => {
  const [confirmVersionId, setConfirmVersionId] = useState<string | null>(null);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/55 p-4">
      <div className="p2a-panel flex max-h-[80vh] w-full max-w-lg flex-col rounded-xl border shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-4 py-3">
          <div className="flex items-center gap-2 font-bold">
            <History className="h-4 w-4 text-[#FF9900]" />
            Immutable Version History (Current: r{currentRevision})
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close version history"
            className="rounded p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-2 overflow-y-auto p-4 text-xs">
          {versions.length === 0 ? (
            <p className="py-6 text-center text-[var(--p2a-text-muted)]">
              No recorded snapshots yet.
            </p>
          ) : (
            versions.map((v) => (
              <div
                key={v.version_id}
                className="p2a-card rounded-lg border p-3 hover:border-[var(--p2a-border-strong)]"
              >
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-bold text-white">
                      r{v.document_revision}
                    </span>
                    <span className="ml-2 font-semibold">{v.summary}</span>
                  </div>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => setConfirmVersionId(v.version_id)}
                    className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium hover:border-amber-400 hover:bg-[var(--p2a-accent-bg)]"
                  >
                    <RotateCcw className="h-3 w-3" /> Restore
                  </button>
                </div>
                <div className="mt-1 flex items-center justify-between text-[10px] text-[var(--p2a-text-muted)]">
                  <span>Actor: {v.actor}</span>
                  <span className="font-mono">{v.version_id}</span>
                </div>

                {confirmVersionId === v.version_id ? (
                  <div className="p2a-btn-accent mt-2 flex items-center justify-between rounded border p-2 text-[11px]">
                    <span>Restore creates a new revision (never deletes history). Proceed?</span>
                    <div className="flex gap-1.5">
                      <button
                        type="button"
                        onClick={() => {
                          setConfirmVersionId(null);
                          onRestore(v.version_id);
                        }}
                        className="rounded bg-emerald-600 px-2 py-0.5 font-semibold text-white hover:bg-emerald-700"
                      >
                        Approve Restore
                      </button>
                      <button
                        type="button"
                        onClick={() => setConfirmVersionId(null)}
                        className="p2a-card rounded border px-2 py-0.5"
                      >
                        Cancel
                      </button>
                    </div>
                  </div>
                ) : null}
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
};
