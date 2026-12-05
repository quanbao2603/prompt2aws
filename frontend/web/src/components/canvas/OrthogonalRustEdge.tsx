/**
 * Rust-authoritative orthogonal edge component (`P0-8`).
 *
 * Renders the exact SVG `<path>` from Rust `EdgeRoute.points`, exact arrowheads from
 * Rust start/end segment tangents, and positions the edge label at Rust `EdgeRoute.label_rect`.
 * ONLY falls back to smooth-step interpolation while either endpoint node is actively
 * being dragged (`srcNode.dragging || tgtNode.dragging`) or when `d.points` has < 2 points.
 */

import React, { useContext } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getSmoothStepPath,
  Position,
  useInternalNode,
  type EdgeProps
} from "@xyflow/react";

import {
  buildRoundedOrthogonalSvgPath,
  computeArrowTransform,
  computeDragFallbackRoute,
  computeRustEdgeLabelCenter,
  normalizeOrthogonalPoints,
  type ArrowTransform,
  type EdgeSide,
  type OrthogonalRustEdgeData
} from "../../canvas/layoutAdapter";
import { CanvasThemeContext } from "./canvasContext";

const SIDE_TO_POS: Record<EdgeSide, Position> = {
  top: Position.Top,
  right: Position.Right,
  bottom: Position.Bottom,
  left: Position.Left
};

const ENTRY_ANGLE: Record<EdgeSide, number> = { left: 0, right: 180, top: 90, bottom: -90 };

const pullBackSide = (x: number, y: number, side: EdgeSide) => ({
  x: x + (side === "left" ? -3 : side === "right" ? 3 : 0),
  y: y + (side === "top" ? -3 : side === "bottom" ? 3 : 0)
});

const rfPositionToSide = (pos: Position | undefined): EdgeSide =>
  pos === Position.Top
    ? "top"
    : pos === Position.Right
      ? "right"
      : pos === Position.Bottom
        ? "bottom"
        : "left";

export const OrthogonalRustEdge: React.FC<EdgeProps> = ({
  id,
  source,
  target,
  sourceX,
  sourceY,
  targetX,
  targetY,
  sourcePosition,
  targetPosition,
  data,
  selected
}) => {
  const d = (data ?? {}) as Partial<OrthogonalRustEdgeData>;
  const srcNode = useInternalNode(source);
  const tgtNode = useInternalNode(target);
  const { resolvedTheme } = useContext(CanvasThemeContext);
  const isDark = resolvedTheme === "dark";

  const direction = (d.direction ?? "one_way").toLowerCase();
  const showEndArrow = direction !== "none";
  const showStartArrow = direction === "bidirectional";

  const isEndpointDragging = Boolean(srcNode?.dragging || tgtNode?.dragging);
  const normalizedRustPoints =
    Array.isArray(d.points) && d.points.length >= 2 ? normalizeOrthogonalPoints(d.points) : [];
  const useRustRoute = !isEndpointDragging && normalizedRustPoints.length >= 2;

  let edgePath: string;
  let labelX: number;
  let labelY: number;
  let endArrow: ArrowTransform;
  let startArrow: ArrowTransform;

  if (useRustRoute) {
    edgePath = buildRoundedOrthogonalSvgPath(normalizedRustPoints, {
      cornerRadius: 8,
      startPullback: showStartArrow ? 3 : 0,
      endPullback: showEndArrow ? 3 : 0
    });
    const lastIdx = normalizedRustPoints.length - 1;
    endArrow = computeArrowTransform(normalizedRustPoints[lastIdx - 1], normalizedRustPoints[lastIdx]);
    startArrow = computeArrowTransform(normalizedRustPoints[1], normalizedRustPoints[0]);
    const labelCenter = computeRustEdgeLabelCenter(normalizedRustPoints, d.labelRect);
    labelX = labelCenter.x;
    labelY = labelCenter.y;
  } else {
    const srcAbs = srcNode?.internals?.positionAbsolute;
    const tgtAbs = tgtNode?.internals?.positionAbsolute;
    const sw = srcNode?.measured?.width ?? srcNode?.width ?? 0;
    const sh = srcNode?.measured?.height ?? srcNode?.height ?? 0;
    const tw = tgtNode?.measured?.width ?? tgtNode?.width ?? 0;
    const th = tgtNode?.measured?.height ?? tgtNode?.height ?? 0;

    let srcSide: EdgeSide = rfPositionToSide(sourcePosition);
    let tgtSide: EdgeSide = rfPositionToSide(targetPosition);
    let eSrcX = sourceX;
    let eSrcY = sourceY;
    let eTgtX = targetX;
    let eTgtY = targetY;

    if (srcAbs && tgtAbs && sw > 0 && sh > 0 && tw > 0 && th > 0) {
      const routed = computeDragFallbackRoute(
        { x: srcAbs.x, y: srcAbs.y, w: sw, h: sh, isService: srcNode?.type === "awsService" },
        { x: tgtAbs.x, y: tgtAbs.y, w: tw, h: th, isService: tgtNode?.type === "awsService" }
      );
      srcSide = routed.srcSide;
      tgtSide = routed.tgtSide;
      eSrcX = routed.srcX;
      eSrcY = routed.srcY;
      eTgtX = routed.tgtX;
      eTgtY = routed.tgtY;
    }

    const pathStart = showStartArrow ? pullBackSide(eSrcX, eSrcY, srcSide) : { x: eSrcX, y: eSrcY };
    const pathEnd = showEndArrow ? pullBackSide(eTgtX, eTgtY, tgtSide) : { x: eTgtX, y: eTgtY };
    const [fallbackPath, fx, fy] = getSmoothStepPath({
      sourceX: pathStart.x,
      sourceY: pathStart.y,
      sourcePosition: SIDE_TO_POS[srcSide],
      targetX: pathEnd.x,
      targetY: pathEnd.y,
      targetPosition: SIDE_TO_POS[tgtSide],
      borderRadius: 12,
      offset: 24
    });
    edgePath = fallbackPath;
    labelX = fx;
    labelY = fy;
    endArrow = { x: eTgtX, y: eTgtY, angleDeg: ENTRY_ANGLE[tgtSide] };
    startArrow = { x: eSrcX, y: eSrcY, angleDeg: ENTRY_ANGLE[srcSide] };
  }

  const isPreviewAdded = d.previewStatus === "added";
  const isDashed =
    isPreviewAdded ||
    d.style === "dashed" ||
    d.relation === "async" ||
    d.relation === "event" ||
    d.relation === "event_trigger" ||
    d.relation === "publishes";

  const strokeColor = isPreviewAdded
    ? isDark
      ? "#34d399"
      : "#10b981"
    : selected
      ? "#FF9900"
      : isDark
        ? "#94a3b8"
        : "#475569";

  return (
    <g data-route-source={useRustRoute ? "rust" : "drag-fallback"}>
      <BaseEdge
        id={id}
        path={edgePath}
        style={{
          stroke: strokeColor,
          strokeWidth: isPreviewAdded || selected ? 2.4 : 1.85,
          strokeLinecap: "round",
          strokeLinejoin: "round",
          strokeDasharray: isDashed ? "6 4" : undefined
        }}
      />
      {showEndArrow ? (
        <polygon
          data-arrow="end"
          points="0,0 -9,-4.2 -7,0 -9,4.2"
          fill={strokeColor}
          transform={`translate(${endArrow.x},${endArrow.y}) rotate(${endArrow.angleDeg})`}
        />
      ) : null}
      {showStartArrow ? (
        <polygon
          data-arrow="start"
          points="0,0 -9,-4.2 -7,0 -9,4.2"
          fill={strokeColor}
          transform={`translate(${startArrow.x},${startArrow.y}) rotate(${startArrow.angleDeg})`}
        />
      ) : null}
      {d.label ? (
        <EdgeLabelRenderer>
          <div
            data-edge-label={id}
            data-label-x={labelX}
            data-label-y={labelY}
            style={{
              position: "absolute",
              transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)`,
              pointerEvents: "none"
            }}
            className="p2a-drawer rounded-md border px-1.5 py-0.5 text-[10px] font-medium shadow-xs"
          >
            {d.label}
          </div>
        </EdgeLabelRenderer>
      ) : null}
    </g>
  );
};
