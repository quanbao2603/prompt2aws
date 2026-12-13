/**
 * Rust-authoritative orthogonal edge geometry helpers (`P0-8`).
 *
 * Converts Rust `EdgeRoute.points` directly into crisp rounded SVG `<path>` geometry,
 * computes exact arrowhead tangents from Rust start/end segments, positions edge labels
 * at Rust `EdgeRoute.label_rect`, and provides a minimal live-drag fallback used ONLY
 * while an endpoint node is actively being dragged or when Rust points are absent.
 */

import type { EdgeRoutingStyleValue, IntPoint, IntRect } from "../api/types";

export interface ArrowTransform {
  x: number;
  y: number;
  angleDeg: number;
}

export interface OrthogonalPathOptions {
  cornerRadius?: number;
  startPullback?: number;
  endPullback?: number;
}

export type EdgeSide = "top" | "right" | "bottom" | "left";

export interface DragNodeBox {
  x: number;
  y: number;
  w: number;
  h: number;
  isService?: boolean;
}

export interface DragFallbackRoute {
  srcSide: EdgeSide;
  tgtSide: EdgeSide;
  srcX: number;
  srcY: number;
  tgtX: number;
  tgtY: number;
}

function roundCoord(n: number): number {
  return Math.round(n * 100) / 100;
}

/**
 * Removes duplicate consecutive points and redundant collinear intermediate waypoints
 * while strictly preserving exact start and end coordinates from Rust `EdgeRoute.points`.
 */
export function normalizeOrthogonalPoints(pts: readonly IntPoint[]): IntPoint[] {
  if (pts.length === 0) return [];
  const d: IntPoint[] = [pts[0]];
  for (let i = 1; i < pts.length; i += 1) {
    const p = d[d.length - 1], c = pts[i];
    if (c.x !== p.x || c.y !== p.y) d.push(c);
  }
  if (d.length <= 2) return d;
  const s: IntPoint[] = [d[0]];
  for (let i = 1; i < d.length - 1; i += 1) {
    const a = s[s.length - 1], b = d[i], c = d[i + 1];
    if (!(a.x === b.x && b.x === c.x) && !(a.y === b.y && b.y === c.y)) s.push(b);
  }
  s.push(d[d.length - 1]);
  return s;
}

function pullBackAlongSegment(
  from: IntPoint,
  to: IntPoint,
  distance: number
): { x: number; y: number } {
  if (distance <= 0) return { x: to.x, y: to.y };
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const len = Math.hypot(dx, dy);
  if (len <= distance * 2 || len === 0) {
    return { x: to.x, y: to.y };
  }
  return {
    x: roundCoord(to.x - (dx / len) * distance),
    y: roundCoord(to.y - (dy / len) * distance)
  };
}

function buildOrthogonalOrBezierPath(
  pts: readonly IntPoint[],
  cornerRadius: number,
  cubicBezier: boolean,
  startPullback: number,
  endPullback: number
): string {
  const start = pullBackAlongSegment(pts[1], pts[0], startPullback);
  const end = pullBackAlongSegment(pts[pts.length - 2], pts[pts.length - 1], endPullback);

  if (pts.length === 2) {
    if (cubicBezier) {
      const dx = end.x - start.x;
      const dy = end.y - start.y;
      const [c1, c2] =
        Math.abs(dx) >= Math.abs(dy)
          ? [
              { x: roundCoord(start.x + dx * 0.5), y: start.y },
              { x: roundCoord(start.x + dx * 0.5), y: end.y }
            ]
          : [
              { x: start.x, y: roundCoord(start.y + dy * 0.5) },
              { x: end.x, y: roundCoord(start.y + dy * 0.5) }
            ];
      return `M ${start.x} ${start.y} C ${c1.x} ${c1.y} ${c2.x} ${c2.y} ${end.x} ${end.y}`;
    }
    return `M ${start.x} ${start.y} L ${end.x} ${end.y}`;
  }

  const cmds: string[] = [`M ${start.x} ${start.y}`];
  for (let i = 1; i < pts.length - 1; i += 1) {
    const prev = i === 1 ? start : pts[i - 1];
    const curr = pts[i];
    const next = i === pts.length - 2 ? end : pts[i + 1];

    const v1x = curr.x - prev.x;
    const v1y = curr.y - prev.y;
    const v2x = next.x - curr.x;
    const v2y = next.y - curr.y;
    const len1 = Math.hypot(v1x, v1y);
    const len2 = Math.hypot(v2x, v2y);
    const r = Math.min(cornerRadius, len1 / 2, len2 / 2);

    if (r <= 0.5 || len1 === 0 || len2 === 0) {
      cmds.push(`L ${curr.x} ${curr.y}`);
      continue;
    }

    const entryX = roundCoord(curr.x - (v1x / len1) * r);
    const entryY = roundCoord(curr.y - (v1y / len1) * r);
    const exitX = roundCoord(curr.x + (v2x / len2) * r);
    const exitY = roundCoord(curr.y + (v2y / len2) * r);
    if (cubicBezier) {
      const cp1x = roundCoord(entryX + 0.6 * (curr.x - entryX));
      const cp1y = roundCoord(entryY + 0.6 * (curr.y - entryY));
      const cp2x = roundCoord(exitX + 0.6 * (curr.x - exitX));
      const cp2y = roundCoord(exitY + 0.6 * (curr.y - exitY));
      cmds.push(`L ${entryX} ${entryY} C ${cp1x} ${cp1y} ${cp2x} ${cp2y} ${exitX} ${exitY}`);
    } else {
      cmds.push(`L ${entryX} ${entryY} Q ${curr.x} ${curr.y} ${exitX} ${exitY}`);
    }
  }

  cmds.push(`L ${end.x} ${end.y}`);
  return cmds.join(" ");
}

/**
 * Renders an exact rounded orthogonal SVG `<path d="...">` directly from Rust `EdgeRoute.points`.
 */
export function buildRoundedOrthogonalSvgPath(
  rawPoints: readonly IntPoint[],
  options?: OrthogonalPathOptions
): string {
  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length < 2) return "";
  return buildOrthogonalOrBezierPath(
    pts,
    options?.cornerRadius ?? 8,
    false,
    options?.startPullback ?? 0,
    options?.endPullback ?? 0
  );
}

/**
 * Renders an SVG `<path d="...">` from Rust `EdgeRoute.points` honoring `routing_style`.
 * Matches Rust `p2a-export` Orthogonal (`R=0`), SmoothStep (`R=8`), Bezier (`R=40`, `0.6` cubic
 * handles), and Straight paths.
 */
export function buildStyledRustEdgeSvgPath(
  rawPoints: readonly IntPoint[],
  routingStyle?: EdgeRoutingStyleValue | null,
  options?: OrthogonalPathOptions
): string {
  const style = routingStyle ?? "smooth_step";
  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length < 2) return "";
  const startPullback = options?.startPullback ?? 0;
  const endPullback = options?.endPullback ?? 0;

  if (style === "orthogonal") {
    return buildOrthogonalOrBezierPath(pts, 0, false, startPullback, endPullback);
  }
  if (style === "smooth_step") {
    return buildOrthogonalOrBezierPath(pts, options?.cornerRadius ?? 8, false, startPullback, endPullback);
  }
  if (style === "bezier") {
    return buildOrthogonalOrBezierPath(pts, options?.cornerRadius ?? 40, true, startPullback, endPullback);
  }
  const first = pts[0];
  const last = pts[pts.length - 1];
  const start = pullBackAlongSegment(last, first, startPullback);
  const end = pullBackAlongSegment(first, last, endPullback);
  return `M ${start.x} ${start.y} L ${end.x} ${end.y}`;
}

/**
 * Computes exact SVG start and end arrowhead transforms honoring `routing_style` tangents.
 */
export function computeStyledEdgeArrows(
  rawPoints: readonly IntPoint[],
  routingStyle?: EdgeRoutingStyleValue | null
): { startArrow: ArrowTransform; endArrow: ArrowTransform } {
  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length < 2) {
    return {
      startArrow: { x: 0, y: 0, angleDeg: 0 },
      endArrow: { x: 0, y: 0, angleDeg: 0 }
    };
  }
  if (routingStyle === "straight") {
    return {
      startArrow: computeArrowTransform(pts[pts.length - 1], pts[0]),
      endArrow: computeArrowTransform(pts[0], pts[pts.length - 1])
    };
  }
  return {
    startArrow: computeArrowTransform(pts[1], pts[0]),
    endArrow: computeArrowTransform(pts[pts.length - 2], pts[pts.length - 1])
  };
}

/**
 * Computes exact SVG arrowhead tip translation and rotation angle (degrees)
 * directly from two consecutive Rust waypoints (`from -> to`).
 */
export function computeArrowTransform(from: IntPoint, to: IntPoint): ArrowTransform {
  const dx = to.x - from.x;
  const dy = to.y - from.y;
  const angleDeg = dx === 0 && dy === 0 ? 0 : roundCoord((Math.atan2(dy, dx) * 180) / Math.PI);
  return { x: to.x, y: to.y, angleDeg };
}

/**
 * Positions an edge label directly at Rust `EdgeRoute.label_rect` center when provided,
 * falling back to the exact arc-length midpoint of Rust `EdgeRoute.points`.
 */
export function computeRustEdgeLabelCenter(
  rawPoints: readonly IntPoint[],
  labelRect?: IntRect | null
): { x: number; y: number } {
  if (
    labelRect &&
    Number.isFinite(labelRect.x) &&
    Number.isFinite(labelRect.y) &&
    Number.isFinite(labelRect.w) &&
    Number.isFinite(labelRect.h)
  ) {
    return {
      x: roundCoord(labelRect.x + labelRect.w / 2),
      y: roundCoord(labelRect.y + labelRect.h / 2)
    };
  }

  const pts = normalizeOrthogonalPoints(rawPoints);
  if (pts.length === 0) return { x: 0, y: 0 };
  if (pts.length === 1) return { x: pts[0].x, y: pts[0].y };

  let totalLen = 0;
  const segLens: number[] = [];
  for (let i = 1; i < pts.length; i += 1) {
    const len = Math.hypot(pts[i].x - pts[i - 1].x, pts[i].y - pts[i - 1].y);
    segLens.push(len);
    totalLen += len;
  }
  if (totalLen === 0) return { x: pts[0].x, y: pts[0].y };

  const half = totalLen / 2;
  let acc = 0;
  for (let i = 0; i < segLens.length; i += 1) {
    const len = segLens[i];
    if (acc + len >= half && len > 0) {
      const t = (half - acc) / len;
      return {
        x: roundCoord(pts[i].x + (pts[i + 1].x - pts[i].x) * t),
        y: roundCoord(pts[i].y + (pts[i + 1].y - pts[i].y) * t)
      };
    }
    acc += len;
  }
  const mid = pts[Math.floor(pts.length / 2)];
  return { x: mid.x, y: mid.y };
}

function boundaryPoint(box: DragNodeBox, side: EdgeSide): { x: number; y: number } {
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  const gap = 4;
  return side === "left"
    ? { x: box.x - gap, y: cy }
    : side === "right"
      ? { x: box.x + box.w + gap, y: cy }
      : side === "top"
        ? { x: cx, y: box.y - gap }
        : { x: cx, y: box.y + box.h + (box.isService ? 26 : gap) };
}

/**
 * Temporary 60fps fallback geometry used ONLY while an endpoint node is actively being dragged
 * (or when Rust has not yet produced >= 2 waypoints). Immediately replaced by Rust `EdgeRoute.points`
 * once drag ends.
 */
export function computeDragFallbackRoute(src: DragNodeBox, tgt: DragNodeBox): DragFallbackRoute {
  const dx = tgt.x + tgt.w / 2 - (src.x + src.w / 2);
  const dy = tgt.y + tgt.h / 2 - (src.y + src.h / 2);
  const [srcSide, tgtSide]: [EdgeSide, EdgeSide] =
    Math.abs(dx) >= Math.abs(dy)
      ? dx >= 0
        ? ["right", "left"]
        : ["left", "right"]
      : dy >= 0
        ? ["bottom", "top"]
        : ["top", "bottom"];
  const sp = boundaryPoint(src, srcSide);
  const tp = boundaryPoint(tgt, tgtSide);
  return { srcSide, tgtSide, srcX: sp.x, srcY: sp.y, tgtX: tp.x, tgtY: tp.y };
}
