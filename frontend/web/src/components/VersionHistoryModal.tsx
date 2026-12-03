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
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/50 p-4">
      <div className="flex max-h-[80vh] w-full max-w-lg flex-col rounded-xl bg-white shadow-2xl">
        <div className="flex items-center justify-between border-b border-slate-200 px-4 py-3">
          <div className="flex items-center gap-2 font-bold text-slate-900">
            <History className="h-4 w-4 text-[#FF9900]" />
            Immutable Version History (Current: r{currentRevision})
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close version history"
            className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 overflow-y-auto p-4 space-y-2 text-xs">
          {versions.length === 0 ? (
            <p className="py-6 text-center text-slate-400">No recorded snapshots yet.</p>
          ) : (
            versions.map((v) => (
              <div
                key={v.version_id}
                className="rounded-lg border border-slate-200 p-3 hover:border-slate-300"
              >
                <div className="flex items-center justify-between gap-2">
                  <div>
                    <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-bold text-white">
                      r{v.document_revision}
                    </span>
                    <span className="ml-2 font-semibold text-slate-900">{v.summary}</span>
                  </div>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => setConfirmVersionId(v.version_id)}
                    className="inline-flex items-center gap-1 rounded border border-slate-300 px-2 py-1 text-[11px] font-medium text-slate-700 hover:bg-amber-50 hover:border-amber-400"
                  >
                    <RotateCcw className="h-3 w-3" /> Restore
                  </button>
                </div>
                <div className="mt-1 flex items-center justify-between text-[10px] text-slate-500">
                  <span>Actor: {v.actor}</span>
                  <span className="font-mono">{v.version_id}</span>
                </div>

                {confirmVersionId === v.version_id ? (
                  <div className="mt-2 flex items-center justify-between rounded bg-amber-50 p-2 text-[11px] text-amber-950">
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
                        className="rounded border border-slate-300 bg-white px-2 py-0.5 text-slate-700"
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
