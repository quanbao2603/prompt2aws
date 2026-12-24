/**
 * Lazy-loaded canvas mutation executors (layout pins, atomic commands, topology patches,
 * alignment, and RAM clipboard duplication). Loaded on first user canvas edit.
 */

import { isRevisionConflictError, type DocumentApiPort } from "../../api/client";
import type {
  AddElementRequest,
  ArchitectureDocument,
  CatalogIconEntry,
  DocumentSummary,
  EdgeChangesPayload,
  IntPoint,
  LayoutPatchRequestPayload,
  LayoutResult,
  TopologyEdge,
  TopologyPatchRequestPayload,
  VersionSummary
} from "../../api/types";
import {
  computeAlignLayoutResult,
  type AlignMode
} from "../../canvas/patches/clipboardAlign";
import { captureClipboardSnapshot, type CanvasClipboardSnapshot } from "../../canvas/patches/clipboardSnapshot";
import { buildSetEdgeRouteLayoutPatch, makeLayoutPatch } from "../../canvas/patches/edgeWaypointBuilder";
import { buildBatchPinLayoutPatch, computeDirectionalPosition, type PinElementTarget, type QuickConnectDirection } from "../../canvas/patches/pinPatchBuilder";
import {
  buildBatchDeleteElementsTopologyPatch,
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildUpdateContainerTopologyPatch,
  buildUpdateEdgeTopologyPatch,
  buildUpdateNodeTopologyPatch,
  type DeleteElementTarget
} from "../../canvas/patches/topologyPatchBuilder";
import type { CommitDocOptions, LatestDocSnapshot, SelectedElement } from "../../canvas/canvasStateTypes";
import { ensureActiveBlankDoc } from "./documentMutationActions";

export type { CanvasClipboardSnapshot };

export const pickPage = (doc: ArchitectureDocument | null, pageId: string) =>
  doc?.pages?.find((p) => p.id === pageId) ?? doc?.pages?.[0] ?? null;

const pickLayout = (layouts: LayoutResult[], pageId: string): LayoutResult | null =>
  layouts.find((l) => l.page_id === pageId) ?? layouts[0] ?? null;

export interface CommitResultPayload {
  document: NonNullable<LatestDocSnapshot["doc"]>;
  summary: DocumentSummary;
  topology_fingerprint: string;
  full_fingerprint: string;
  layouts: LayoutResult[];
}

export interface MutationExecCtx {
  api: DocumentApiPort;
  commitDocState: (
    docId: string,
    doc: NonNullable<LatestDocSnapshot["doc"]>,
    rev: number,
    topoFp: string,
    fullFp: string,
    layout: LayoutResult | null,
    opts?: CommitDocOptions
  ) => void;
  setSelected: (sel: SelectedElement | null) => void;
  setDocuments: React.Dispatch<React.SetStateAction<DocumentSummary[]>>;
  setVersions: React.Dispatch<React.SetStateAction<VersionSummary[]>>;
  refreshDocLists: (docId: string) => Promise<void>;
  loadDocument: (docId: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

export async function applyMutationCommit(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  res: CommitResultPayload,
  msg: string,
  opts?: { fit?: boolean; select?: SelectedElement; refresh?: boolean }
) {
  ctx.commitDocState(
    cur.docId,
    res.document,
    res.summary.document_revision,
    res.topology_fingerprint,
    res.full_fingerprint,
    pickLayout(res.layouts, cur.pageId),
    { pageId: cur.pageId, ...(opts?.fit ? { fit: true } : {}) }
  );
  if (opts?.select) ctx.setSelected(opts.select);
  if (opts?.refresh === false) {
    ctx.setDocuments((prev) => prev.map((d) => (d.id === res.summary.id ? res.summary : d)));
    ctx.setVersions(await ctx.api.listVersions(cur.docId));
  } else {
    await ctx.refreshDocLists(cur.docId);
  }
  ctx.showInfo(msg);
}

async function withRollback<T>(ctx: MutationExecCtx, docId: string, fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch (err) {
    if (!isRevisionConflictError(err)) void ctx.loadDocument(docId);
    throw err;
  }
}

export async function execLayoutMutation(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  built: { payload: LayoutPatchRequestPayload; successMsg: string } | null
) {
  if (!cur.docId || !built) return;
  await withRollback(ctx, cur.docId, async () =>
    applyMutationCommit(ctx, cur, await ctx.api.applyLayoutPatch(cur.docId, built.payload), built.successMsg, { refresh: false })
  );
}

export async function execTopologyMutation(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  built: { payload: TopologyPatchRequestPayload; successMsg: string; onBeforeApply?: () => void } | null
) {
  if (!cur.docId || !cur.doc || !built) return;
  built.onBeforeApply?.();
  await applyMutationCommit(ctx, cur, await ctx.api.applyTopologyPatch(cur.docId, built.payload), built.successMsg);
}

export async function execPinElements(ctx: MutationExecCtx, cur: LatestDocSnapshot, items: PinElementTarget[]) {
  await execLayoutMutation(ctx, cur, {
    payload: buildBatchPinLayoutPatch(cur.pageId, cur.revision, cur.fullFp, items, `drag-${Date.now()}`),
    successMsg: items.length === 1
      ? `Saved position for "${items[0].id}" at (${Math.round(items[0].x)}, ${Math.round(items[0].y)}).`
      : `Saved positions for ${items.length} elements.`
  });
}

function computeViewportPinPosition(
  getCenter: (() => { x: number; y: number }) | null,
  layout: LayoutResult | null,
  elementType: "node" | "container"
): { x: number; y: number } | undefined {
  if (!getCenter) return undefined;
  const center = getCenter();
  let x = Math.round(center.x - (elementType === "node" ? 32 : 140));
  let y = Math.round(center.y - (elementType === "node" ? 32 : 90));
  const occ = Object.values(elementType === "node" ? layout?.nodes ?? {} : layout?.containers ?? {}).map((v) =>
    "body_rect" in v ? v.body_rect : v.outer_rect
  );
  for (let i = 0; i < 8 && occ.some((r) => Math.abs(r.x - x) < 22 && Math.abs(r.y - y) < 22); i += 1) {
    x += 28;
    y += 28;
  }
  return { x, y };
}

const reqId = (p: string) => `${p}-${Date.now()}`;

const baseAddReq = (
  cur: LatestDocSnapshot,
  entry: CatalogIconEntry,
  element_type: "node" | "container",
  reqPrefix: string
): AddElementRequest => ({
  expected_document_revision: cur.revision,
  page_id: cur.pageId,
  element_type,
  catalog_entry_id: entry.id,
  slug: entry.slug,
  label: entry.name,
  request_id: reqId(reqPrefix)
});

export async function execAddCatalogService(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  entry: CatalogIconEntry,
  selected: SelectedElement | null,
  getCenter: (() => { x: number; y: number }) | null,
  dropOverride?: { parentId?: string | null; position?: { x: number; y: number } }
) {
  const target = cur.docId && cur.doc ? cur : await ensureActiveBlankDoc(ctx);
  const isGroup = entry.kind.toLowerCase() === "group";
  const elType = isGroup ? "container" : "node";
  const preferredParent = dropOverride ? dropOverride.parentId ?? null : (isGroup && selected?.type === "container" ? selected.id : null);
  const pinPosition = dropOverride?.position ?? (elType === "node" ? computeViewportPinPosition(getCenter, target.layout, "node") : undefined);
  const res = await ctx.api.addElementAtomic(target.docId, {
    ...baseAddReq(target, entry, elType, "web-add"),
    preferred_parent_id: preferredParent,
    pin_position: pinPosition
  });
  const added = res.added_type === "container" ? pickPage(res.document, target.pageId)?.topology?.containers?.find((c) => c.id === res.added_id) : null;
  const msg = added
    ? `Added AWS container "${entry.name}" (${added.kind})${added.parent ? ` in ${added.parent}` : ""}.`
    : `Added AWS service "${entry.name}".`;
  await applyMutationCommit(ctx, target, res, msg, { select: { type: res.added_type, id: res.added_id } });
}

export async function execQuickConnectService(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  sourceNodeId: string,
  direction: QuickConnectDirection,
  entry: CatalogIconEntry
) {
  if (!cur.docId || !cur.doc) return;
  const sourceNode = pickPage(cur.doc, cur.pageId)?.topology?.nodes?.find((n) => n.id === sourceNodeId);
  if (!sourceNode) return;
  const sourceRect = cur.layout?.nodes?.[sourceNodeId]?.body_rect ?? null;
  const res = await ctx.api.addElementAtomic(cur.docId, {
    ...baseAddReq(cur, entry, "node", "web-qconn"),
    quick_connect_from: { source_node_id: sourceNodeId },
    pin_position: sourceRect ? computeDirectionalPosition(sourceRect, direction) : undefined
  });
  await applyMutationCommit(ctx, cur, res, `Connected "${sourceNode.label}" -> "${entry.name}".`, { select: { type: res.added_type, id: res.added_id } });
}

export async function execDocAtomic(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  exec: () => Promise<CommitResultPayload>,
  msg: string,
  fit = false
) {
  if (cur.docId && cur.doc) await withRollback(ctx, cur.docId, async () => applyMutationCommit(ctx, cur, await exec(), msg, { fit }));
}

export async function execAutoLayout(ctx: MutationExecCtx, cur: LatestDocSnapshot, adoptVisual: boolean) {
  await execDocAtomic(
    ctx, cur,
    () => ctx.api.autoLayoutAtomic(cur.docId, {
      expected_document_revision: cur.revision, page_id: cur.pageId,
      adopt_visual_containment: adoptVisual, request_id: reqId(adoptVisual ? "web-auto" : "web-clear")
    }),
    adoptVisual ? "Auto-layout applied." : "Cleared pins and re-ran layout.", true
  );
}

export async function execMoveNodeParent(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  nodeId: string,
  newParentId: string | null,
  pinPosition?: { x: number; y: number }
) {
  await execDocAtomic(
    ctx,
    cur,
    () =>
      ctx.api.moveNodeParentAtomic(cur.docId, {
        expected_document_revision: cur.revision,
        page_id: cur.pageId,
        node_id: nodeId,
        new_parent_id: newParentId,
        ...(pinPosition ? { pin_position: { x: Math.round(pinPosition.x), y: Math.round(pinPosition.y) } } : {}),
        request_id: reqId("web-move")
      }),
    newParentId ? `Moved "${nodeId}" into "${newParentId}".` : `Moved "${nodeId}" to root.`
  );
}

export async function execUpdateElementMeta(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  kind: "node" | "container",
  id: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> }
) {
  const payload =
    kind === "node"
      ? buildUpdateNodeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, id, changes)
      : buildUpdateContainerTopologyPatch(cur.pageId, cur.revision, cur.topoFp, id, changes);
  await execTopologyMutation(ctx, cur, { payload, successMsg: `Saved changes to "${id}".` });
}

export async function execDeleteElements(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  items: DeleteElementTarget[]
) {
  const page = pickPage(cur.doc, cur.pageId);
  if (!page) return;
  const payload = buildBatchDeleteElementsTopologyPatch(
    cur.pageId,
    cur.revision,
    cur.topoFp,
    items,
    page.topology?.containers ?? [],
    page.topology?.nodes ?? [],
    page.topology?.edges ?? [],
    true
  );
  const ops = payload.patch.operations;
  if (ops.length === 0) return;
  const firstOp = ops[0];
  const successMsg = ops.length === 1 && "id" in firstOp
    ? `Deleted ${firstOp.op.replace("delete_", "")} "${firstOp.id}" (saved).`
    : `Deleted ${ops.length} elements (saved).`;
  await execTopologyMutation(ctx, cur, {
    payload,
    successMsg,
    onBeforeApply: () => ctx.setSelected(null)
  });
}

export async function execAlignSelected(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  selectedIds: string[],
  mode: AlignMode
) {
  if (!cur.docId || !cur.layout) return;
  const page = pickPage(cur.doc, cur.pageId);
  const res = computeAlignLayoutResult(selectedIds, cur.layout, mode, page);
  if (res.operations.length < 2) {
    if (res.blockedReason) ctx.showInfo(res.blockedReason);
    return;
  }
  const payload = makeLayoutPatch(cur.pageId, cur.revision, cur.fullFp, `align-${mode}-${Date.now()}`, res.operations);
  await execLayoutMutation(ctx, cur, {
    payload,
    successMsg: mode.startsWith("distribute_")
      ? `Distributed ${payload.patch.operations.length} elements (${mode === "distribute_h" ? "horizontal" : "vertical"}).`
      : `Aligned ${payload.patch.operations.length} elements (${mode}).`
  });
}

export async function execDuplicateFromSnapshot(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  snapshot: CanvasClipboardSnapshot,
  pasteCount: number,
  crossPage: boolean
) {
  const page = pickPage(cur.doc, cur.pageId);
  if (!cur.docId || !cur.doc || !page) return;
  if (snapshot.containers.length === 0 && snapshot.nodes.length === 0) return;

  const pin_positions: Record<string, { x: number; y: number; w?: number; h?: number }> = {};
  for (const { container, rect } of snapshot.containers) {
    if (rect) pin_positions[container.id] = { x: rect.x, y: rect.y, w: rect.w, h: rect.h };
  }
  for (const { node, rect } of snapshot.nodes) {
    if (rect) pin_positions[node.id] = { x: rect.x, y: rect.y };
  }

  await withRollback(ctx, cur.docId, async () => {
    const res = await ctx.api.duplicateElementsAtomic(cur.docId, {
      expected_document_revision: cur.revision,
      ...(crossPage ? {} : { source_page_id: cur.pageId }),
      target_page_id: cur.pageId,
      snapshot: {
        containers: snapshot.containers.map((c) => c.container),
        nodes: snapshot.nodes.map((n) => n.node),
        edges: snapshot.edges,
        pin_positions
      },
      offset_x: 40,
      offset_y: 40,
      paste_count: Math.max(1, pasteCount),
      request_id: `web-dup-${Date.now()}`
    });
    const msg = `${crossPage ? `Pasted ${res.duplicated_ids.length} element(s) to page "${cur.pageId}"` : `Duplicated ${res.duplicated_ids.length} element(s)`}.${
      res.fidelity_warnings?.length ? ` (${res.fidelity_warnings.length} notice(s): ${res.fidelity_warnings.join("; ")})` : ""
    }`;
    await applyMutationCommit(ctx, cur, res, msg, {
      select: res.duplicated_ids.length === 1 ? res.duplicated_ids[0] : undefined
    });
  });
}

export function captureSnapForIds(cur: LatestDocSnapshot, ids: string[]): CanvasClipboardSnapshot | null {
  return captureClipboardSnapshot(new Set(ids), pickPage(cur.doc, cur.pageId), cur.layout);
}

export async function execConnectNodes(ctx: MutationExecCtx, cur: LatestDocSnapshot, sourceNodeId: string, targetNodeId: string) {
  const page = pickPage(cur.doc, cur.pageId);
  const nodes = page?.topology?.nodes ?? [];
  const src = nodes.find((n) => n.id === sourceNodeId), tgt = nodes.find((n) => n.id === targetNodeId);
  const edges = page?.topology?.edges ?? [];
  if (!src || !tgt) return;
  if (edges.some((e) => e.from === sourceNodeId && e.to === targetNodeId)) {
    ctx.showInfo(`"${src.label}" is already connected to "${tgt.label}".`);
    return;
  }
  await execTopologyMutation(ctx, cur, {
    payload: buildConnectNodesTopologyPatch(cur.pageId, cur.revision, cur.topoFp, sourceNodeId, targetNodeId, new Set(edges.map((e) => e.id))).payload,
    successMsg: `Connected "${src.label}" -> "${tgt.label}".`
  });
}

export async function execSetEdgeWaypoints(ctx: MutationExecCtx, cur: LatestDocSnapshot, edgeId: string, waypoints: IntPoint[]) {
  if (!cur.doc) return;
  await execLayoutMutation(ctx, cur, {
    payload: buildSetEdgeRouteLayoutPatch(cur.pageId, cur.revision, cur.fullFp, edgeId, waypoints, pickPage(cur.doc, cur.pageId)?.layout_overrides?.edges?.[edgeId]),
    successMsg: `${waypoints.length === 0 ? "Reset" : "Updated"} route for "${edgeId}".`
  });
}

export async function execApplyEdgePatch(ctx: MutationExecCtx, cur: LatestDocSnapshot, edgeId: string, resolveChanges: (edge: TopologyEdge) => EdgeChangesPayload, verb: string) {
  const edges = pickPage(cur.doc, cur.pageId)?.topology?.edges ?? [];
  const edge = edges.find((e) => e.id === edgeId);
  if (!edge) return;
  const changes = resolveChanges(edge);
  await execTopologyMutation(ctx, cur, {
    payload: buildUpdateEdgeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, edgeId, changes),
    successMsg: `${verb} edge "${edgeId}".`
  });
}

export {
  execAddAnnotation,
  execSetEdgeRoutingStyle,
  execUpdateAnnotation
} from "./annotationActions";
export { execReparentNodesBatch } from "./canvasBatchActions";

export async function execDeleteEdge(ctx: MutationExecCtx, cur: LatestDocSnapshot, edgeId: string) {
  await execTopologyMutation(ctx, cur, {
    payload: buildDeleteElementTopologyPatch(cur.pageId, cur.revision, cur.topoFp, "edge", edgeId, false),
    successMsg: `Deleted edge "${edgeId}".`,
    onBeforeApply: () => ctx.setSelected(null)
  });
}
