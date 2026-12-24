import type { IntPoint } from "../api/types";
import { normalizeOrthogonalPoints } from "./rustEdgePath";

export interface EdgeWaypointHandle {
  key: string;
  kind: "bend" | "segment";
  x: number;
  y: number;
  pointIndex?: number;
  segmentIndex?: number;
  insertAtIndex: number;
}

export function computeEdgeHandles(rawPoints: readonly IntPoint[]): EdgeWaypointHandle[] {
  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length < 2) return [];
  const handles: EdgeWaypointHandle[] = [];
  for (let i = 1; i < pts.length - 1; i += 1) {
    handles.push({ key: `bend-${i}`, kind: "bend", x: pts[i].x, y: pts[i].y, pointIndex: i, insertAtIndex: i - 1 });
  }
  for (let i = 0; i < pts.length - 1; i += 1) {
    const a = pts[i], b = pts[i + 1];
    if (Math.hypot(b.x - a.x, b.y - a.y) < (pts.length === 2 ? 8 : 24)) continue;
    handles.push({ key: `seg-${i}`, kind: "segment", x: Math.round((a.x + b.x) / 2), y: Math.round((a.y + b.y) / 2), segmentIndex: i, insertAtIndex: i });
  }
  return handles;
}
