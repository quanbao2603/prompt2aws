import React, { useEffect, useState } from "react";
import { Eye, GitCompare, History, RotateCcw, X } from "lucide-react";

import type { VersionDiffResponseDto, VersionSummary } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { VersionPreviewSlot } from "../hooks/usePreviewCoordinator";

interface VersionHistoryModalProps {
  open: boolean;
  versions: VersionSummary[];
  currentRevision: number;
  busy: boolean;
  onClose: () => void;
  onRestore: (versionId: string) => Promise<void> | void;
  onInspectDiff?: (versionId: string) => Promise<VersionDiffResponseDto>;
  onPreviewVersion?: (slot: VersionPreviewSlot) => void;
}

export function buildVersionPreviewDiff(diff: VersionDiffResponseDto): PreviewDiffSets {
  const join = (pick: (p: VersionDiffResponseDto["pages"][number]) => string[]) =>
    new Set(diff.pages.flatMap(pick));
  // Never mark layout_only_* IDs as deleted/removed; only semantic removals belong in deleted*.
  return {
    addedNodes: join((p) => p.added_node_ids),
    updatedNodes: join((p) => p.updated_node_ids),
    deletedNodes: join((p) => p.removed_node_ids),
    addedContainers: join((p) => p.added_container_ids),
    updatedContainers: join((p) => p.updated_container_ids),
    deletedContainers: join((p) => p.removed_container_ids),
    addedEdges: join((p) => p.added_edge_ids),
    updatedEdges: join((p) => p.updated_edge_ids),
    deletedEdges: join((p) => p.removed_edge_ids)
  };
}

export const VersionHistoryModal: React.FC<VersionHistoryModalProps> = ({
  open,
  versions,
  currentRevision,
  busy,
  onClose,
  onRestore,
  onInspectDiff,
  onPreviewVersion
}) => {
  const [confirmVersionId, setConfirmVersionId] = useState<string | null>(null);
  const [diffsById, setDiffsById] = useState<Record<string, VersionDiffResponseDto>>({});
  const [loadingDiffId, setLoadingDiffId] = useState<string | null>(null);
  const [diffErrors, setDiffErrors] = useState<Record<string, string>>({});

  useEffect(() => {
    if (!open) {
      setConfirmVersionId(null);
      setDiffsById({});
      setDiffErrors({});
      setLoadingDiffId(null);
    }
  }, [open, currentRevision]);

  if (!open) return null;

  const inspectDiff = async (versionId: string) => {
    if (!onInspectDiff || loadingDiffId === versionId) return;
    setLoadingDiffId(versionId);
    setDiffErrors((prev) => {
      const next = { ...prev };
      delete next[versionId];
      return next;
    });
    try {
      const res = await onInspectDiff(versionId);
      setDiffsById((prev) => ({ ...prev, [versionId]: res }));
    } catch (err) {
      setDiffErrors((prev) => ({
        ...prev,
        [versionId]: err instanceof Error ? err.message : String(err)
      }));
    } finally {
      setLoadingDiffId((cur) => (cur === versionId ? null : cur));
    }
  };

  const triggerPreview = (v: VersionSummary, diff: VersionDiffResponseDto) => {
    const s = diff.summary;
    const added = s.added_nodes + s.added_containers + s.added_edges;
    const removed = s.removed_nodes + s.removed_containers + s.removed_edges;
    const updated = s.updated_nodes + s.updated_containers + s.updated_edges;
    const layoutOnly = s.layout_only_nodes + s.layout_only_containers + s.layout_only_edges;
    onPreviewVersion?.({
      versionId: v.version_id,
      label: `Version Preview: r${diff.version_revision} (vs live r${diff.live_revision})`,
      summary: `+${added} -${removed} ~${updated} · layout-only ${layoutOnly}`,
      document: diff.snapshot_document,
      layouts: diff.page_layouts,
      diff: buildVersionPreviewDiff(diff),
      onApprove: async () => {
        await onRestore(v.version_id);
      }
    });
  };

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
            versions.map((v) => {
              const diff = diffsById[v.version_id];
              const diffErr = diffErrors[v.version_id];
              return (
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
                    <div className="flex shrink-0 items-center gap-1">
                      {onInspectDiff ? (
                        <button
                          type="button"
                          disabled={busy || loadingDiffId === v.version_id}
                          data-testid={`version-inspect-diff-btn-${v.version_id}`}
                          onClick={() => void inspectDiff(v.version_id)}
                          className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium hover:border-[#FF9900]"
                        >
                          <GitCompare className="h-3 w-3" />
                          {loadingDiffId === v.version_id ? "Diffing..." : "Inspect Diff"}
                        </button>
                      ) : null}
                      <button
                        type="button"
                        disabled={busy}
                        onClick={() => setConfirmVersionId(v.version_id)}
                        className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium hover:border-amber-400 hover:bg-[var(--p2a-accent-bg)]"
                      >
                        <RotateCcw className="h-3 w-3" /> Restore
                      </button>
                    </div>
                  </div>
                  <div className="mt-1 flex items-center justify-between text-[10px] text-[var(--p2a-text-muted)]">
                    <span>Actor: {v.actor}</span>
                    <span className="font-mono">{v.version_id}</span>
                  </div>

                  {diffErr ? (
                    <div className="p2a-badge-danger mt-2 rounded border px-2 py-1 text-[11px]">
                      {diffErr}
                    </div>
                  ) : null}

                  {diff ? (
                    <div
                      data-testid={`version-diff-panel-${v.version_id}`}
                      className="mt-2 space-y-1.5 rounded border border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] p-2 text-[11px]"
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="font-semibold">
                          Restore diff (live r{diff.live_revision} → r{diff.version_revision})
                        </span>
                        {onPreviewVersion ? (
                          <button
                            type="button"
                            disabled={busy}
                            data-testid={`version-preview-canvas-btn-${v.version_id}`}
                            onClick={() => triggerPreview(v, diff)}
                            className="inline-flex items-center gap-1 rounded bg-[#FF9900] px-2 py-0.5 text-[11px] font-semibold text-slate-950 disabled:opacity-50"
                          >
                            <Eye className="h-3 w-3" /> Preview on Canvas
                          </button>
                        ) : null}
                      </div>
                      {diff.layout_unavailable_reason ? (
                        <div className="p2a-btn-accent rounded border px-2 py-1 text-[10px]">
                          Layout unavailable: {diff.layout_unavailable_reason}
                        </div>
                      ) : null}
                      <div className="space-y-1">
                        {diff.pages.map((p) => {
                          const add = p.added_node_ids.length + p.added_container_ids.length + p.added_edge_ids.length;
                          const rem = p.removed_node_ids.length + p.removed_container_ids.length + p.removed_edge_ids.length;
                          const upd = p.updated_node_ids.length + p.updated_container_ids.length + p.updated_edge_ids.length;
                          const lay = p.layout_only_node_ids.length + p.layout_only_container_ids.length + p.layout_only_edge_ids.length;
                          return (
                            <div key={p.page_id} className="flex items-center justify-between gap-2 text-[10px]">
                              <span className="truncate font-medium">
                                {p.page_name} ({p.status})
                              </span>
                              <span className="shrink-0 font-mono">
                                +{add} -{rem} ~{upd} · layout-only {lay}
                              </span>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  ) : null}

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
              );
            })
          )}
        </div>
      </div>
    </div>
  );
};
