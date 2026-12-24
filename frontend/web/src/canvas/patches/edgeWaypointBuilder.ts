/**
 * Pure edge waypoint handle computation and `LayoutOperation::SetEdgeRoute` builders.
 * Always preserves existing `EdgeLayoutOverride` fields (`source_port`, `target_port`,
 * `label_offset`, `color`) because Rust `apply_set_edge_route` replaces the full entry.
 */

import type {
  EdgeLayoutOverride,
  EdgeRoutingStyleValue,
  IntPoint,
  LayoutOperationPayload,
  LayoutPatchRequestPayload
} from "../../api/types";
import { computeEdgeHandles, type EdgeWaypointHandle } from "../edgeHandles";
import { normalizeOrthogonalPoints } from "../rustEdgePath";

export { computeEdgeHandles, type EdgeWaypointHandle };

export function makeLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  requestId: string,
  operations: LayoutPatchRequestPayload["patch"]["operations"]
): LayoutPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations
    }
  };
}

export const EDGE_WAYPOINT_GRID = 10;

/** Snaps a scalar coordinate to the nearest `grid` increment (default 10px). */
export function snapToGrid(value: number, grid = EDGE_WAYPOINT_GRID): number {
  const step = grid > 0 ? grid : 1;
  const snapped = Math.round(value / step) * step;
  return snapped === 0 ? 0 : snapped;
}

/**
 * Computes snapped interior `waypoints` resulting from dragging a bend or segment handle.
 */
export function applyHandleDragWaypoints(
  basePoints: readonly IntPoint[],
  handle: EdgeWaypointHandle,
  nextPos: IntPoint,
  grid = EDGE_WAYPOINT_GRID
): IntPoint[] {
  const pts = normalizeOrthogonalPoints(basePoints);
  const interior: IntPoint[] =
    pts.length > 2
      ? pts.slice(1, -1).map((p) => ({ x: Math.round(p.x), y: Math.round(p.y) }))
      : [];
  const snapped: IntPoint = {
    x: snapToGrid(nextPos.x, grid),
    y: snapToGrid(nextPos.y, grid)
  };

  if (handle.kind === "bend" && handle.pointIndex !== undefined) {
    const idx = handle.pointIndex - 1;
    if (idx >= 0 && idx < interior.length) {
      interior[idx] = snapped;
      return interior;
    }
  }

  const insertAt = Math.max(0, Math.min(interior.length, handle.insertAtIndex));
  interior.splice(insertAt, 0, snapped);
  return interior;
}

/**
 * Mirrors Rust `orthogonalize_waypoint_chain` so live drag preview matches post-commit geometry.
 */
export function orthogonalizePreviewPoints(
  start: IntPoint,
  waypoints: readonly IntPoint[],
  end: IntPoint
): IntPoint[] {
  const chain: IntPoint[] = [start, ...waypoints, end];
  if (chain.length <= 1) return chain;
  const out: IntPoint[] = [chain[0]];
  for (let i = 1; i < chain.length; i += 1) {
    const prev = out[out.length - 1];
    const next = chain[i];
    if (prev.x !== next.x && prev.y !== next.y) {
      out.push({ x: next.x, y: prev.y });
    }
    if (prev.x !== next.x || prev.y !== next.y) {
      out.push(next);
    }
  }
  return normalizeOrthogonalPoints(out);
}

/**
 * Builds a single `LayoutOperation::SetEdgeRoute` operation preserving existing
 * `source_port`, `target_port`, `label_offset`, `color`, and `routing_style` from `layout_overrides.edges[id]`.
 */
export function buildSetEdgeRouteOp(
  edgeId: string,
  waypoints: readonly IntPoint[],
  existingOverride?: EdgeLayoutOverride | null,
  grid = EDGE_WAYPOINT_GRID,
  routingStyleUpdate?: EdgeRoutingStyleValue | null
): LayoutOperationPayload {
  const snappedWaypoints = waypoints.map((wp) => ({
    x: snapToGrid(wp.x, grid),
    y: snapToGrid(wp.y, grid)
  }));
  const routingFields: { routing_style?: EdgeRoutingStyleValue; clear_routing_style?: boolean } =
    routingStyleUpdate === null
      ? { clear_routing_style: true }
      : routingStyleUpdate !== undefined
        ? { routing_style: routingStyleUpdate }
        : existingOverride?.routing_style
          ? { routing_style: existingOverride.routing_style }
          : {};
  return {
    op: "set_edge_route",
    id: edgeId,
    ...(existingOverride?.source_port != null
      ? { source_port: existingOverride.source_port }
      : {}),
    ...(existingOverride?.target_port != null
      ? { target_port: existingOverride.target_port }
      : {}),
    waypoints: snappedWaypoints,
    ...(existingOverride?.label_offset != null
      ? { label_offset: existingOverride.label_offset }
      : {}),
    ...(existingOverride?.color != null ? { color: existingOverride.color } : {}),
    ...routingFields
  };
}

/** Builds a pure `LayoutPatch` updating or clearing (`waypoints: []`) a single edge route. */
export function buildSetEdgeRouteLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  edgeId: string,
  waypoints: readonly IntPoint[],
  existingOverride?: EdgeLayoutOverride | null,
  requestId = `edge-route-${Date.now()}`
): LayoutPatchRequestPayload {
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, [
    buildSetEdgeRouteOp(edgeId, waypoints, existingOverride)
  ]);
}

/** Builds a pure `LayoutPatch` updating or clearing per-edge `routing_style` while preserving route overrides. */
export function buildSetEdgeRoutingStyleLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  edgeId: string,
  routingStyle: EdgeRoutingStyleValue | null,
  existingOverride?: EdgeLayoutOverride | null,
  requestId = `edge-style-${Date.now()}`
): LayoutPatchRequestPayload {
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, [
    buildSetEdgeRouteOp(edgeId, existingOverride?.waypoints ?? [], existingOverride, EDGE_WAYPOINT_GRID, routingStyle)
  ]);
}

export function attachEdgeWaypointDrag(opts: {
  handle: EdgeWaypointHandle;
  startClientX: number;
  startClientY: number;
  basePoints: IntPoint[];
  screenToFlow: (pt: { x: number; y: number }) => { x: number; y: number };
  onPreview: (preview: { handleKey: string; handlePos: IntPoint; waypoints: IntPoint[]; points: IntPoint[] } | null) => void;
  onCommit: (waypoints: IntPoint[]) => void;
  onCleanupRef: { current: (() => void) | null };
}): () => void {
  const { handle, startClientX, startClientY, basePoints, screenToFlow, onPreview, onCommit, onCleanupRef } = opts;
  let latestWaypoints: IntPoint[] | null = null;
  const onMove = (moveEv: PointerEvent) => {
    if (Math.hypot(moveEv.clientX - startClientX, moveEv.clientY - startClientY) < 2 && !latestWaypoints) return;
    const flowPt = screenToFlow({ x: moveEv.clientX, y: moveEv.clientY });
    const snapped: IntPoint = { x: snapToGrid(flowPt.x, 10), y: snapToGrid(flowPt.y, 10) };
    const waypoints = applyHandleDragWaypoints(basePoints, handle, snapped, 10);
    latestWaypoints = waypoints;
    onPreview({ handleKey: handle.key, handlePos: snapped, waypoints, points: orthogonalizePreviewPoints(basePoints[0], waypoints, basePoints[basePoints.length - 1]) });
  };
  const cleanup = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onCancel);
    onCleanupRef.current = null;
  };
  const onUp = () => { cleanup(); onPreview(null); if (latestWaypoints) onCommit(latestWaypoints); };
  const onCancel = () => { cleanup(); onPreview(null); };
  onCleanupRef.current = cleanup;
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onCancel);
  return cleanup;
}
