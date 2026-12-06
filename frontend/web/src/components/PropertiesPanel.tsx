import React, { Suspense, lazy, useEffect, useMemo, useState } from "react";
import { Save, Trash2, X } from "lucide-react";

import type { ArchitectureDocument, EdgeChangesPayload } from "../api/types";
import { collectDescendantContainerIds, findReverseDuplicateEdge } from "../canvas/layoutAdapter";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";

const EdgePropertiesForm = lazy(() => import("./EdgePropertiesForm"));

interface PropertiesPanelProps {
  document: ArchitectureDocument | null;
  activePageId?: string;
  selected: SelectedElement | null;
  busy: boolean;
  onClose: () => void;
  onUpdateNode: (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => void;
  onUpdateContainer: (containerId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => void;
  onUpdateEdge?: (edgeId: string, changes: EdgeChangesPayload) => void;
  onReverseEdge?: (edgeId: string) => void;
  onResetEdgeWaypoints?: (edgeId: string) => void;
  onDelete: (type: "node" | "container" | "edge", id: string) => void;
}

export const PropertiesPanel: React.FC<PropertiesPanelProps> = ({
  document, activePageId, selected, busy, onClose,
  onUpdateNode, onUpdateContainer, onUpdateEdge, onReverseEdge, onResetEdgeWaypoints, onDelete
}) => {
  const page =
    document?.pages?.find((p) => p.id === activePageId) ??
    (!activePageId ? document?.pages?.[0] ?? null : null);
  const pageNotFound = Boolean(document && activePageId && !page);
  const pageContainers = page?.topology?.containers ?? [];
  const pageNodes = page?.topology?.nodes ?? [];
  const pageEdges = page?.topology?.edges ?? [];
  const node = selected?.type === "node" ? pageNodes.find((n) => n.id === selected.id) ?? null : null;
  const container = selected?.type === "container" ? pageContainers.find((c) => c.id === selected.id) ?? null : null;
  const edge = selected?.type === "edge" ? pageEdges.find((e) => e.id === selected.id) ?? null : null;

  const [label, setLabel] = useState("");
  const [subtitle, setSubtitle] = useState("");
  const [parent, setParent] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  useEffect(() => {
    setConfirmDelete(false);
    const target = node ?? container;
    if (target) {
      setLabel(target.label);
      setSubtitle(target.subtitle ?? "");
      setParent(target.parent ?? "");
    }
  }, [node, container]);

  const availableParents = useMemo(() => {
    if (!container) return pageContainers;
    const disallowed = collectDescendantContainerIds(container.id, pageContainers);
    return pageContainers.filter((c) => !disallowed.has(c.id));
  }, [container, pageContainers]);

  if (pageNotFound) {
    return (
      <div data-testid="properties-page-not-found" className="p2a-panel border-b p-3 text-xs">
        <div className="mb-1 flex items-center justify-between">
          <span className="font-mono text-[11px] font-semibold text-amber-500">PAGE_NOT_FOUND</span>
          <button type="button" onClick={onClose} aria-label="Close inspector" className="rounded p-0.5 text-[var(--p2a-text-muted)]"><X className="h-3.5 w-3.5" /></button>
        </div>
        <p className="text-[var(--p2a-text-muted)]">Page "{activePageId}" not found.</p>
      </div>
    );
  }

  if (!selected || (!node && !container && !edge) || !page) return null;

  const commitIfDirty = (nextLabel: string, nextSubtitle: string, nextParent: string) => {
    const trimmedLabel = nextLabel.trim();
    const target = node ?? container;
    if (!trimmedLabel || !target) return;
    const normalizedSub = nextSubtitle.trim() ? nextSubtitle.trim() : null;
    const normalizedParent = nextParent ? nextParent : null;
    const currentSub = target.subtitle ?? null;
    const currentParent = target.parent ?? null;
    if (trimmedLabel === target.label && normalizedSub === currentSub && normalizedParent === currentParent) return;
    const patch = {
      label: trimmedLabel,
      subtitle: normalizedSub,
      ...(normalizedParent !== currentParent ? { parent: normalizedParent } : {})
    };
    if (node) onUpdateNode(node.id, patch);
    else if (container) onUpdateContainer(container.id, patch);
  };

  const lblCls = "mb-0.5 block text-[11px] font-medium text-[var(--p2a-text-secondary)]";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <div className="p2a-panel border-b p-3 text-xs">
      <div className="mb-2 flex items-center justify-between">
        <div>
          <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 text-[10px] font-bold uppercase text-[var(--p2a-text-secondary)]">
            {selected.type}
          </span>
          <span className="ml-1.5 font-mono text-[11px] font-semibold">{selected.id}</span>
        </div>
        <button
          type="button"
          onClick={onClose}
          aria-label="Close inspector"
          className="rounded p-0.5 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      {edge ? (
        <Suspense fallback={null}>
          <EdgePropertiesForm
            edge={edge}
            reverseConflictId={findReverseDuplicateEdge(pageEdges, edge)?.id ?? null}
            busy={busy}
            onUpdateEdge={onUpdateEdge ?? (() => undefined)}
            onReverseEdge={onReverseEdge ?? (() => undefined)}
            onResetWaypoints={onResetEdgeWaypoints ?? (() => undefined)}
            onDeleteEdge={(id) => onDelete("edge", id)}
          />
        </Suspense>
      ) : (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            commitIfDirty(label, subtitle, parent);
          }}
          className="space-y-2"
        >
          <div>
            <label className={lblCls}>Label</label>
            <input
              type="text"
              aria-label="Label"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
              onBlur={() => commitIfDirty(label, subtitle, parent)}
              className={inpCls}
            />
          </div>
          <div>
            <label className={lblCls}>Subtitle</label>
            <input
              type="text"
              aria-label="Subtitle"
              value={subtitle}
              onChange={(e) => setSubtitle(e.target.value)}
              onBlur={() => commitIfDirty(label, subtitle, parent)}
              placeholder="Optional CIDR, port, tier..."
              className={`${inpCls} placeholder:text-[var(--p2a-text-muted)]`}
            />
          </div>
          <div>
            <label className={lblCls}>Parent Container</label>
            <select
              aria-label="Parent Container"
              value={parent}
              onChange={(e) => {
                const nextParent = e.target.value;
                setParent(nextParent);
                commitIfDirty(label, subtitle, nextParent);
              }}
              className={inpCls}
            >
              <option value="" className="p2a-option">(Top-level)</option>
              {availableParents.map((c) => (
                <option key={c.id} value={c.id} className="p2a-option">{c.label} ({c.kind})</option>
              ))}
            </select>
          </div>
          <div className="flex flex-wrap items-center gap-1.5 pt-1">
            <button
              type="submit"
              disabled={busy || !label.trim()}
              className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
            >
              <Save className="h-3 w-3" /> Save
            </button>
            {!confirmDelete ? (
              <button
                type="button"
                disabled={busy}
                onClick={() => setConfirmDelete(true)}
                className="p2a-btn-danger ml-auto inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium hover:opacity-85"
              >
                <Trash2 className="h-3 w-3" /> Delete
              </button>
            ) : null}
          </div>
          {confirmDelete ? (
            <div className="p2a-badge-danger rounded-md border p-2 text-[11px]">
              <p className="font-semibold">Confirm destructive delete?</p>
              <div className="mt-1.5 flex gap-1.5">
                <button type="button" disabled={busy} onClick={() => { setConfirmDelete(false); onDelete(selected.type, selected.id); }} className="rounded bg-red-600 px-2 py-0.5 font-semibold text-white">Confirm Delete</button>
                <button type="button" onClick={() => setConfirmDelete(false)} className="p2a-card rounded border px-2 py-0.5">Cancel</button>
              </div>
            </div>
          ) : null}
        </form>
      )}
    </div>
  );
};
