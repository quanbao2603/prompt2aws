import React, { useEffect, useState } from "react";

import type { VersionDiffResponseDto, VersionSummary } from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { VersionPreviewSlot } from "../hooks/usePreviewCoordinator";
import { ModalShell } from "./ModalShell";
import { IcoCompare, IcoEye, IcoHistory, IcoRefresh } from "./SvgIcon";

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
  const j = (k: keyof VersionDiffResponseDto["pages"][number]) =>
    new Set(diff.pages.flatMap((p) => p[k] as string[]));
  return {
    addedNodes: j("added_node_ids"),
    updatedNodes: j("updated_node_ids"),
    deletedNodes: j("removed_node_ids"),
    addedContainers: j("added_container_ids"),
    updatedContainers: j("updated_container_ids"),
    deletedContainers: j("removed_container_ids"),
    addedEdges: j("added_edge_ids"),
    updatedEdges: j("updated_edge_ids"),
    deletedEdges: j("removed_edge_ids")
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
    <ModalShell
      open={open}
      onClose={onClose}
      ariaLabel="Immutable Version History"
      closeLabel="Close version history"
      maxWidth="max-w-lg"
      icon={<IcoHistory className="h-4 w-4 p2a-aws" />}
      title={`Immutable Version History (Current: r${currentRevision})`}
    >
      <div className="p2a-s2 flex-1 overflow-y-auto p-4 text-xs">
          {versions.length === 0 ? (
            <p className="py-6 text-center p2a-muted">
              No recorded snapshots yet.
            </p>
          ) : (
            versions.map((v) => {
              const diff = diffsById[v.version_id];
              const diffErr = diffErrors[v.version_id];
              return (
                <div key={v.version_id} className="p2a-card rounded-lg border p-3 p2a-hb">
                  <div className="p2a-row">
                    <div>
                      <span className="rounded bg-slate-900 px-1.5 py-0.5 font-mono p2a-xs font-bold text-white">r{v.document_revision}</span>
                      <span className="ml-2 font-semibold">{v.summary}</span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      {onInspectDiff ? (
                        <button type="button" disabled={busy || loadingDiffId === v.version_id} data-testid={`version-inspect-diff-btn-${v.version_id}`} onClick={() => void inspectDiff(v.version_id)} className="p2a-cbtn">
                          <IcoCompare className="h-3 w-3" /> {loadingDiffId === v.version_id ? "Diffing..." : "Inspect Diff"}
                        </button>
                      ) : null}
                      <button type="button" disabled={busy} onClick={() => setConfirmVersionId(v.version_id)} className="p2a-cbtn p2a-hacc">
                        <IcoRefresh className="h-3 w-3" /> Restore
                      </button>
                    </div>
                  </div>
                  <div className="p2a-row p2a-muted mt-1 p2a-xs"><span>Actor: {v.actor}</span><span className="font-mono">{v.version_id}</span></div>
                  {diffErr ? <div className="p2a-badge-danger mt-2 rounded border px-2 py-1 p2a-sm">{diffErr}</div> : null}
                  {diff ? (
                    <div data-testid={`version-diff-panel-${v.version_id}`} className="p2a-s1 mt-2 rounded border p2a-bdr p2a-bg-s p-2 p2a-sm">
                      <div className="p2a-row">
                        <span className="font-semibold">Restore diff (live r{diff.live_revision} → r{diff.version_revision})</span>
                        {onPreviewVersion ? (
                          <button type="button" disabled={busy} data-testid={`version-preview-canvas-btn-${v.version_id}`} onClick={() => triggerPreview(v, diff)} className="p2a-btn-amber py-0.5 p2a-sm">
                            <IcoEye className="h-3 w-3" /> Preview on Canvas
                          </button>
                        ) : null}
                      </div>
                      {diff.layout_unavailable_reason ? <div className="p2a-btn-accent rounded border px-2 py-1 p2a-xs">Layout unavailable: {diff.layout_unavailable_reason}</div> : null}
                      <div className="p2a-s1">
                        {diff.pages.map((p) => {
                          const sum = (a: unknown[], b: unknown[], c: unknown[]) => a.length + b.length + c.length;
                          return (
                            <div key={p.page_id} className="p2a-row p2a-xs">
                              <span className="truncate font-medium">{p.page_name} ({p.status})</span>
                              <span className="shrink-0 font-mono">
                                +{sum(p.added_node_ids, p.added_container_ids, p.added_edge_ids)} -{sum(p.removed_node_ids, p.removed_container_ids, p.removed_edge_ids)} ~{sum(p.updated_node_ids, p.updated_container_ids, p.updated_edge_ids)} · layout-only {sum(p.layout_only_node_ids, p.layout_only_container_ids, p.layout_only_edge_ids)}
                              </span>
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  ) : null}
                  {confirmVersionId === v.version_id ? (
                    <div className="p2a-btn-accent p2a-row mt-2 rounded border p-2 p2a-sm">
                      <span>Restore creates a new revision (never deletes history). Proceed?</span>
                      <div className="flex gap-1.5">
                        <button type="button" onClick={() => { setConfirmVersionId(null); onRestore(v.version_id); }} className="p2a-btn-emerald py-0.5 p2a-sm">Approve Restore</button>
                        <button type="button" onClick={() => setConfirmVersionId(null)} className="p2a-card rounded border px-2 py-0.5">Cancel</button>
                      </div>
                    </div>
                  ) : null}
                </div>
              );
            })
          )}
        </div>
    </ModalShell>
  );
};
