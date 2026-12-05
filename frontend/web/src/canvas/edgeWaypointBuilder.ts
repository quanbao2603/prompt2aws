/**
 * Pure edge waypoint handle computation and `LayoutOperation::SetEdgeRoute` builders.
 * Always preserves existing `EdgeLayoutOverride` fields (`source_port`, `target_port`,
 * `label_offset`, `color`) because Rust `apply_set_edge_route` replaces the full entry.
 */

import type {
  EdgeLayoutOverride,
  IntPoint,
  LayoutOperationPayload,
  LayoutPatchRequestPayload
} from "../api/types";
import { makeLayoutPatch } from "./pinPatchBuilder";
import { normalizeOrthogonalPoints } from "./rustEdgePath";

export const EDGE_WAYPOINT_GRID = 10;

export interface EdgeWaypointHandle {
  key: string;
  kind: "bend" | "segment";
  x: number;
  y: number;
  pointIndex?: number;
  segmentIndex?: number;
  insertAtIndex: number;
}

/** Snaps a scalar coordinate to the nearest `grid` increment (default 10px). */
export function snapToGrid(value: number, grid = EDGE_WAYPOINT_GRID): number {
  const step = grid > 0 ? grid : 1;
  const snapped = Math.round(value / step) * step;
  return snapped === 0 ? 0 : snapped;
}

/**
 * Computes draggable bend handles (interior orthogonal vertices) and segment midpoint
 * handles for a selected Rust orthogonal edge route.
 */
export function computeEdgeHandles(rawPoints: readonly IntPoint[]): EdgeWaypointHandle[] {
  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length < 2) return [];

  const handles: EdgeWaypointHandle[] = [];
  for (let i = 1; i < pts.length - 1; i += 1) {
    handles.push({
      key: `bend-${i}`,
      kind: "bend",
      x: pts[i].x,
      y: pts[i].y,
      pointIndex: i,
      insertAtIndex: i - 1
    });
  }

  for (let i = 0; i < pts.length - 1; i += 1) {
    const a = pts[i];
    const b = pts[i + 1];
    const len = Math.hypot(b.x - a.x, b.y - a.y);
    const minLen = pts.length === 2 ? 8 : 24;
    if (len < minLen) continue;
    handles.push({
      key: `seg-${i}`,
      kind: "segment",
      x: Math.round((a.x + b.x) / 2),
      y: Math.round((a.y + b.y) / 2),
      segmentIndex: i,
      insertAtIndex: i
    });
  }

  return handles;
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
 * `source_port`, `target_port`, `label_offset`, and `color` from `layout_overrides.edges[id]`.
 */
export function buildSetEdgeRouteOp(
  edgeId: string,
  waypoints: readonly IntPoint[],
  existingOverride?: EdgeLayoutOverride | null,
  grid = EDGE_WAYPOINT_GRID
): LayoutOperationPayload {
  const snappedWaypoints = waypoints.map((wp) => ({
    x: snapToGrid(wp.x, grid),
    y: snapToGrid(wp.y, grid)
  }));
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
    ...(existingOverride?.color != null ? { color: existingOverride.color } : {})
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
