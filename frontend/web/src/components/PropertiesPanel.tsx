import React, { Suspense, lazy, useEffect, useMemo, useState } from "react";

import { IcoCheck, IcoTrash, IcoX } from "./SvgIcon";

import type { AnnotationKind, ArchitectureDocument, EdgeChangesPayload, EdgeRoutingStyleValue } from "../api/types";
import { collectDescendantContainerIds, findReverseDuplicateEdge } from "../canvas/topologyPatchBuilder";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";

const EdgePropertiesForm = lazy(() => import("./EdgePropertiesForm"));
const AnnotationPropertiesForm = lazy(() => import("./AnnotationPropertiesForm"));

interface PropertiesPanelProps {
  document: ArchitectureDocument | null;
  activePageId?: string;
  selected: SelectedElement | null;
  busy: boolean;
  edgeDescriptionSupported?: boolean;
  maxEdgeDescriptionBytes?: number;
  onClose: () => void;
  onUpdateNode: (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => void;
  onUpdateContainer: (containerId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => void;
  onUpdateEdge?: (edgeId: string, changes: EdgeChangesPayload) => void;
  onUpdateEdgeRouting?: (edgeId: string, routingStyle: EdgeRoutingStyleValue | null) => void;
  onReverseEdge?: (edgeId: string) => void;
  onResetEdgeWaypoints?: (edgeId: string) => void;
  onUpdateAnnotation?: (annotationId: string, changes: { kind?: AnnotationKind; text?: string; attach_to?: string | null; parent?: string | null }) => void;
  onDelete: (type: "node" | "container" | "edge" | "annotation", id: string) => void;
}

export const PropertiesPanel: React.FC<PropertiesPanelProps> = ({
  document, activePageId, selected, busy, edgeDescriptionSupported = true, maxEdgeDescriptionBytes = 16384, onClose,
  onUpdateNode, onUpdateContainer, onUpdateEdge, onUpdateEdgeRouting, onReverseEdge, onResetEdgeWaypoints, onUpdateAnnotation, onDelete
}) => {
  const page =
    document?.pages?.find((p) => p.id === activePageId) ??
    (!activePageId ? document?.pages?.[0] ?? null : null);
  const pageNotFound = Boolean(document && activePageId && !page);
  const pageContainers = page?.topology?.containers ?? [];
  const pageNodes = page?.topology?.nodes ?? [];
  const pageEdges = page?.topology?.edges ?? [];
  const pageAnnotations = page?.topology?.annotations ?? [];
  const node = selected?.type === "node" ? pageNodes.find((n) => n.id === selected.id) ?? null : null;
  const ctr = selected?.type === "container" ? pageContainers.find((c) => c.id === selected.id) ?? null : null;
  const edge = selected?.type === "edge" ? pageEdges.find((e) => e.id === selected.id) ?? null : null;
  const ann = selected?.type === "annotation" ? pageAnnotations.find((a) => a.id === selected.id) ?? null : null;

  const [label, setLabel] = useState("");
  const [subtitle, setSubtitle] = useState("");
  const [parent, setParent] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);

  useEffect(() => {
    setConfirmDelete(false);
    const target = node ?? ctr;
    if (target) {
      setLabel(target.label);
      setSubtitle(target.subtitle ?? "");
      setParent(target.parent ?? "");
    }
  }, [node, ctr]);

  const availableParents = useMemo(() => {
    if (!ctr) return pageContainers;
    const disallowed = collectDescendantContainerIds(ctr.id, pageContainers);
    return pageContainers.filter((c) => !disallowed.has(c.id));
  }, [ctr, pageContainers]);

  if (pageNotFound) {
    return (
      <div data-testid="properties-page-not-found" className="p2a-panel border-b p-3 text-xs">
        <div className="mb-1 flex items-center justify-between">
          <span className="font-mono p2a-sm font-semibold text-amber-500">PAGE_NOT_FOUND</span>
          <button type="button" onClick={onClose} aria-label="Close inspector" className="rounded p-0.5 p2a-muted"><IcoX className="h-3.5 w-3.5" /></button>
        </div>
        <p className="p2a-muted">Page "{activePageId}" not found.</p>
      </div>
    );
  }

  if (!selected || (!node && !ctr && !edge && !ann) || !page) return null;

  const commitIfDirty = (nextLabel: string, nextSubtitle: string, nextParent: string) => {
    const trimmedLabel = nextLabel.trim();
    const target = node ?? ctr;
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
    else if (ctr) onUpdateContainer(ctr.id, patch);
  };

  const lblCls = "p2a-lbl";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <div className="p2a-panel border-b p-3 text-xs">
          <div className="p2a-row">
            <div>
              <span className="p2a-chip uppercase">{selected.type}</span>
              <span className="ml-1.5 font-mono p2a-sm font-semibold">{selected.id}</span>
            </div>
            <button type="button" onClick={onClose} aria-label="Close inspector" className="p2a-close"><IcoX className="h-3.5 w-3.5" /></button>
          </div>
          {edge ? (
            <Suspense fallback={null}>
              <EdgePropertiesForm
                edge={edge}
                routingStyle={page.layout_overrides?.edges?.[edge.id]?.routing_style ?? null}
                reverseConflictId={findReverseDuplicateEdge(pageEdges, edge)?.id ?? null}
                busy={busy}
                edgeDescriptionSupported={edgeDescriptionSupported}
                maxEdgeDescriptionBytes={maxEdgeDescriptionBytes}
                onUpdateEdge={onUpdateEdge ?? (() => undefined)}
                onUpdateEdgeRouting={onUpdateEdgeRouting}
                onReverseEdge={onReverseEdge ?? (() => undefined)}
                onResetWaypoints={onResetEdgeWaypoints ?? (() => undefined)}
                onDeleteEdge={(id) => onDelete("edge", id)}
              />
            </Suspense>
          ) : ann ? (
            <Suspense fallback={null}>
              <AnnotationPropertiesForm
                annotation={ann}
                containers={pageContainers}
                nodes={pageNodes}
                edges={pageEdges}
                busy={busy}
                onUpdateAnnotation={onUpdateAnnotation ?? (() => undefined)}
                onDeleteAnnotation={(id) => onDelete("annotation", id)}
              />
            </Suspense>
          ) : (
            <form onSubmit={(e) => { e.preventDefault(); commitIfDirty(label, subtitle, parent); }} className="p2a-s2">
              {([
                ["Label", label, setLabel, undefined],
                ["Subtitle", subtitle, setSubtitle, "Optional CIDR, port, tier..."]
              ] as const).map(([lbl, val, setFn, ph]) => (
                <div key={lbl}>
                  <label className={lblCls}>{lbl}</label>
                  <input type="text" aria-label={lbl} value={val} onChange={(e) => setFn(e.target.value)} onBlur={() => commitIfDirty(label, subtitle, parent)} placeholder={ph} className={inpCls} />
                </div>
              ))}
              <div>
                <label className={lblCls}>Parent Container</label>
                <select aria-label="Parent Container" value={parent} onChange={(e) => { const nextP = e.target.value; setParent(nextP); commitIfDirty(label, subtitle, nextP); }} className={inpCls}>
                  <option value="" className="p2a-option">(Top-level)</option>
                  {availableParents.map((c) => <option key={c.id} value={c.id} className="p2a-option">{c.label} ({c.kind})</option>)}
                </select>
              </div>
              {typeof (node ?? ctr)?.metadata?.description === "string" && ((node ?? ctr)?.metadata?.description as string).trim() ? (
                <div data-testid="metadata-description-readonly">
                  <label className={lblCls}>Description (read-only)</label>
                  <p className="p2a-bg-s p2a-bdr rounded border px-2 py-1 text-xs whitespace-pre-wrap break-words p2a-sub">
                    {(node ?? ctr)?.metadata?.description as string}
                  </p>
                </div>
              ) : (node ?? ctr)?.metadata?.description !== undefined ? (
                <p data-testid="metadata-description-nonstring" className="p2a-xs p2a-muted italic">
                  Structured metadata description preserved (read-only).
                </p>
              ) : null}
              <div className="flex flex-wrap items-center gap-1.5 pt-1">
                <button type="submit" disabled={busy || !label.trim()} className="p2a-btn-navy p2a-sm"><IcoCheck className="h-3 w-3" /> Save</button>
                {!confirmDelete ? (
                  <button type="button" disabled={busy} onClick={() => setConfirmDelete(true)} className="p2a-btn-danger ml-auto inline-flex items-center gap-1 rounded border px-2 py-1 p2a-sm font-medium hover:opacity-85">
                    <IcoTrash className="h-3 w-3" /> Delete
                  </button>
                ) : null}
              </div>
              {confirmDelete ? (
                <div className="p2a-badge-danger rounded-md border p-2 p2a-sm">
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
