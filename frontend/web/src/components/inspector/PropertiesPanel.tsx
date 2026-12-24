import React, { Suspense, lazy, useEffect, useMemo, useState } from "react";

import { IcoCheck, IcoTrash, IcoX } from "../SvgIcon";

import type { AnnotationKind, ArchitectureDocument, EdgeChangesPayload, EdgeRoutingStyleValue } from "../../api/types";
import { collectDescendantContainerIds, findReverseDuplicateEdge } from "../../canvas/patches/topologyPatchBuilder";
import type { SelectedElement } from "../canvas/ArchitectureCanvas";
import { NodePostureSection } from "./NodePostureSection";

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
  onUpdateNode: (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> }) => void;
  onUpdateContainer: (containerId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> }) => void;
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

  const target = node ?? ctr;
  const targetKey = target ? `${page?.id ?? ""}:${selected?.type ?? ""}:${target.id}` : "";
  const targetDesc = typeof target?.metadata?.description === "string" ? target.metadata.description : "";

  const [draft, setDraft] = useState<{
    key: string;
    label: string;
    subtitle: string;
    parent: string;
    description: string;
  }>({
    key: targetKey,
    label: target?.label ?? "",
    subtitle: target?.subtitle ?? "",
    parent: target?.parent ?? "",
    description: targetDesc
  });
  const [confirmDelete, setConfirmDelete] = useState(false);

  const isCurrentDraft = draft.key === targetKey;
  const label = isCurrentDraft ? draft.label : (target?.label ?? "");
  const subtitle = isCurrentDraft ? draft.subtitle : (target?.subtitle ?? "");
  const parent = isCurrentDraft ? draft.parent : (target?.parent ?? "");
  const description = isCurrentDraft ? draft.description : targetDesc;

  const setLabel = (v: string) => setDraft({ key: targetKey, label: v, subtitle, parent, description });
  const setSubtitle = (v: string) => setDraft({ key: targetKey, label, subtitle: v, parent, description });
  const setParent = (v: string) => setDraft({ key: targetKey, label, subtitle, parent: v, description });
  const setDescription = (v: string) => setDraft({ key: targetKey, label, subtitle, parent, description: v });

  useEffect(() => {
    setConfirmDelete(false);
    if (target) {
      setDraft({
        key: targetKey,
        label: target.label,
        subtitle: target.subtitle ?? "",
        parent: target.parent ?? "",
        description: targetDesc
      });
    }
  }, [node, ctr, target, targetKey, targetDesc]);

  const availableParents = useMemo(() => {
    if (!ctr) return pageContainers;
    const disallowed = collectDescendantContainerIds(ctr.id, pageContainers);
    return pageContainers.filter((c) => !disallowed.has(c.id));
  }, [ctr, pageContainers]);

  if (pageNotFound) {
    return (
      <div data-testid="properties-page-not-found" className="p2a-panel border-b p-3 text-xs">
        <div className="mb-1 flex items-center justify-between">
          <span className="font-mono p2a-sm font-semibold p2a-twarn">PAGE_NOT_FOUND</span>
          <button type="button" onClick={onClose} aria-label="Close inspector" className="rounded p-0.5 p2a-muted"><IcoX className="h-3.5 w-3.5" /></button>
        </div>
        <p className="p2a-muted">Page "{activePageId}" not found.</p>
      </div>
    );
  }

  if (!selected || (!node && !ctr && !edge && !ann) || !page) return null;

  const rawMetaDesc = (node ?? ctr)?.metadata?.description;
  const hasNonStringDesc = rawMetaDesc !== undefined && typeof rawMetaDesc !== "string";

  const commitIfDirty = (nextLabel: string, nextSubtitle: string, nextParent: string, nextDesc: string) => {
    const trimmedLabel = nextLabel.trim();
    if (!trimmedLabel || !target) return;
    const nSub = nextSubtitle.trim() || null, nPar = nextParent || null, nDesc = nextDesc.trim();
    const curDesc = typeof target.metadata?.description === "string" ? target.metadata.description : "";
    const descChanged = !hasNonStringDesc && nDesc !== curDesc.trim();
    if (trimmedLabel === target.label && nSub === (target.subtitle ?? null) && nPar === (target.parent ?? null) && !descChanged) return;
    const nextMeta = descChanged ? (() => { const m = { ...(target.metadata ?? {}) }; if (nDesc) m.description = nDesc; else delete m.description; return m; })() : undefined;
    const patch = { label: trimmedLabel, subtitle: nSub, ...(nPar !== (target.parent ?? null) ? { parent: nPar } : {}), ...(nextMeta ? { metadata: nextMeta } : {}) };
    (node ? onUpdateNode : onUpdateContainer)(target.id, patch);
  };

  const lblCls = "p2a-lbl";
  const inpCls = "p2a-input w-full rounded border px-2 py-1 text-xs";

  return (
    <div className="p2a-panel overflow-y-auto border-b p-3 text-xs">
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
            <form onSubmit={(e) => { e.preventDefault(); commitIfDirty(label, subtitle, parent, description); }} className="p2a-s2">
              {([
                ["Label", label, setLabel, undefined],
                ["Subtitle", subtitle, setSubtitle, "CIDR, port, tier..."]
              ] as const).map(([lbl, val, setFn, ph]) => (
                <div key={lbl}>
                  <label className={lblCls}>{lbl}</label>
                  <input type="text" aria-label={lbl} value={val} onChange={(e) => setFn(e.target.value)} onBlur={() => commitIfDirty(label, subtitle, parent, description)} placeholder={ph} className={inpCls} />
                </div>
              ))}
              <div>
                <label className={lblCls}>Parent Container</label>
                <select aria-label="Parent Container" value={parent} onChange={(e) => { const nextP = e.target.value; setParent(nextP); commitIfDirty(label, subtitle, nextP, description); }} className={inpCls}>
                  <option value="" className="p2a-option">(Top-level)</option>
                  {availableParents.map((c) => <option key={c.id} value={c.id} className="p2a-option">{c.label} ({c.kind})</option>)}
                </select>
              </div>
              {hasNonStringDesc ? (
                <p data-testid="metadata-description-nonstring" className="p2a-xs p2a-muted">
                  Structured metadata description preserved (read-only).
                </p>
              ) : (
                <div>
                  <label className={lblCls}>Description</label>
                  {description.trim() ? <span data-testid="metadata-description-readonly" className="sr-only">{description}</span> : null}
                  <textarea
                    rows={2}
                    aria-label="Description"
                    data-testid="metadata-description-input"
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                    onBlur={() => commitIfDirty(label, subtitle, parent, description)}
                    placeholder="Architecture notes..."
                    className={inpCls}
                  />
                </div>
              )}
              {node || ctr ? (
                <NodePostureSection
                  node={node ?? undefined}
                  container={ctr ?? undefined}
                  busy={busy}
                  onUpdateMetadata={(metadata) => node ? onUpdateNode(node.id, { metadata }) : ctr ? onUpdateContainer(ctr.id, { metadata }) : undefined}
                />
              ) : null}
              <div className="flex flex-wrap items-center gap-1.5 pt-1">
                <button type="submit" disabled={busy || !label.trim()} className="p2a-btn-navy p2a-sm"><IcoCheck className="h-3 w-3" /> Save</button>
                {!confirmDelete ? (
                  <button type="button" disabled={busy} onClick={() => setConfirmDelete(true)} className="p2a-btn-danger p2a-ib ml-auto px-2 py-1 p2a-sm hover:opacity-90">
                    <IcoTrash className="h-3 w-3" /> Delete
                  </button>
                ) : null}
              </div>
              {confirmDelete ? (
                <div className="p2a-badge-danger rounded-md border p-2 p2a-sm">
                  <p className="font-semibold">Delete element?</p>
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
