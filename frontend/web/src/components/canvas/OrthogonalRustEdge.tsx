/**
 * Rust-authoritative orthogonal edge component (`P0-8`) with selected-edge waypoint editing.
 *
 * Renders the exact SVG `<path>` from Rust `EdgeRoute.points`, exact arrowheads from
 * Rust start/end segment tangents, and positions the edge label at Rust `EdgeRoute.label_rect`.
 * When `selected` and `CanvasEdgeRouteContext` is active, renders draggable 10px-snapped
 * waypoint handles emitting a single `SetEdgeRoute` on `pointerup` (double-click clears).
 */

import React, { Suspense, createContext, useContext, useEffect, useRef, useState } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getSmoothStepPath,
  Position,
  useInternalNode,
  useReactFlow,
  type EdgeProps
} from "@xyflow/react";

import type { IntPoint } from "../../api/types";
import {
  applyHandleDragWaypoints,
  buildRoundedOrthogonalSvgPath,
  computeArrowTransform,
  computeDragFallbackRoute,
  computeEdgeHandles,
  computeRustEdgeLabelCenter,
  normalizeOrthogonalPoints,
  orthogonalizePreviewPoints,
  snapToGrid,
  type ArrowTransform,
  type EdgeSide,
  type EdgeWaypointHandle,
  type OrthogonalRustEdgeData
} from "../../canvas/layoutAdapter";
import { CanvasInlineRenameContext, CanvasThemeContext } from "./canvasContext";

const InlineRenameInput = React.lazy(() =>
  import("./InlineRenameInput").then((m) => ({ default: m.InlineRenameInput }))
);

export const CanvasEdgeRouteContext = createContext<
  ((edgeId: string, waypoints: IntPoint[]) => void) | null
>(null);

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

interface DragPreviewState {
  handleKey: string;
  handlePos: IntPoint;
  waypoints: IntPoint[];
  points: IntPoint[];
}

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
  const onSetEdgeWaypoints = useContext(CanvasEdgeRouteContext);
  const inlineRename = useContext(CanvasInlineRenameContext);
  const { screenToFlowPosition } = useReactFlow();
  const isDark = resolvedTheme === "dark";
  const [editing, setEditing] = useState(false);
  const canRename = Boolean(inlineRename && !inlineRename.disabled);

  const [dragPreview, setDragPreview] = useState<DragPreviewState | null>(null);
  const cleanupDragRef = useRef<(() => void) | null>(null);

  useEffect(() => () => cleanupDragRef.current?.(), []);

  const direction = (d.direction ?? "one_way").toLowerCase();
  const showEndArrow = direction !== "none";
  const showStartArrow = direction === "bidirectional";

  const isEndpointDragging = Boolean(srcNode?.dragging || tgtNode?.dragging);
  const normalizedRustPoints =
    Array.isArray(d.points) && d.points.length >= 2 ? normalizeOrthogonalPoints(d.points) : [];
  const useRustRoute = !isEndpointDragging && normalizedRustPoints.length >= 2;
  const activePoints = dragPreview ? dragPreview.points : normalizedRustPoints;

  let edgePath: string;
  let labelX: number;
  let labelY: number;
  let endArrow: ArrowTransform;
  let startArrow: ArrowTransform;

  if (useRustRoute) {
    edgePath = buildRoundedOrthogonalSvgPath(activePoints, {
      cornerRadius: 8,
      startPullback: showStartArrow ? 3 : 0,
      endPullback: showEndArrow ? 3 : 0
    });
    const lastIdx = activePoints.length - 1;
    endArrow = computeArrowTransform(activePoints[lastIdx - 1], activePoints[lastIdx]);
    startArrow = computeArrowTransform(activePoints[1], activePoints[0]);
    const labelCenter = computeRustEdgeLabelCenter(activePoints, dragPreview ? null : d.labelRect);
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

  const startHandleDrag = (ev: React.PointerEvent<SVGCircleElement>, handle: EdgeWaypointHandle) => {
    if (!onSetEdgeWaypoints || !useRustRoute || ev.button !== 0) return;
    ev.stopPropagation();
    ev.preventDefault();
    cleanupDragRef.current?.();

    const basePoints = normalizedRustPoints;
    const startX = ev.clientX;
    const startY = ev.clientY;
    let latestWaypoints: IntPoint[] | null = null;

    const onMove = (moveEv: PointerEvent) => {
      if (Math.hypot(moveEv.clientX - startX, moveEv.clientY - startY) < 2 && !latestWaypoints) {
        return;
      }
      const flowPt = screenToFlowPosition({ x: moveEv.clientX, y: moveEv.clientY });
      const snapped: IntPoint = { x: snapToGrid(flowPt.x, 10), y: snapToGrid(flowPt.y, 10) };
      const waypoints = applyHandleDragWaypoints(basePoints, handle, snapped, 10);
      const previewPts = orthogonalizePreviewPoints(
        basePoints[0],
        waypoints,
        basePoints[basePoints.length - 1]
      );
      latestWaypoints = waypoints;
      setDragPreview({ handleKey: handle.key, handlePos: snapped, waypoints, points: previewPts });
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      cleanupDragRef.current = null;
    };
    const onUp = () => {
      cleanup();
      setDragPreview(null);
      if (latestWaypoints) onSetEdgeWaypoints(id, latestWaypoints);
    };
    const onCancel = () => {
      cleanup();
      setDragPreview(null);
    };

    cleanupDragRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  };

  const showHandles = Boolean(selected && useRustRoute && onSetEdgeWaypoints);
  const handles = showHandles ? computeEdgeHandles(normalizedRustPoints) : [];

  const isPreviewAdded = d.previewStatus === "added";
  const styleObj = typeof d.style === "object" && d.style !== null ? d.style : null;
  const isAnimated = isPreviewAdded || Boolean(styleObj?.animated);
  const isDashed =
    isPreviewAdded ||
    Boolean(styleObj?.dashed) ||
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
    <g
      data-route-source={useRustRoute ? "rust" : "drag-fallback"}
      data-edge-direction={direction}
      data-edge-dashed={isDashed ? "true" : "false"}
      data-edge-animated={isAnimated ? "true" : "false"}
    >
      <BaseEdge
        id={id}
        path={edgePath}
        style={{
          stroke: strokeColor,
          strokeWidth: isPreviewAdded || selected || styleObj?.emphasis === "primary" ? 2.4 : 1.85,
          strokeLinecap: "round",
          strokeLinejoin: "round",
          strokeDasharray: isDashed || isAnimated ? "6 4" : undefined,
          opacity: styleObj?.emphasis === "muted" ? 0.65 : undefined
        }}
      />
      {canRename ? (
        <path
          d={edgePath}
          fill="none"
          stroke="transparent"
          strokeWidth={12}
          data-testid={`edge-rename-hit-${id}`}
          style={{ pointerEvents: "stroke", cursor: "pointer" }}
          onDoubleClick={(ev) => {
            ev.stopPropagation();
            ev.preventDefault();
            setEditing(true);
          }}
        />
      ) : null}
      {[
        showEndArrow ? (["end", endArrow] as const) : null,
        showStartArrow ? (["start", startArrow] as const) : null
      ].map((arrow) =>
        arrow ? (
          <polygon
            key={arrow[0]}
            data-arrow={arrow[0]}
            points="0,0 -9,-4.2 -7,0 -9,4.2"
            fill={strokeColor}
            transform={`translate(${arrow[1].x},${arrow[1].y}) rotate(${arrow[1].angleDeg})`}
          />
        ) : null
      )}
      {handles.map((h, idx) => {
        const pos = dragPreview?.handleKey === h.key ? dragPreview.handlePos : h;
        return (
          <circle
            key={h.key}
            cx={pos.x}
            cy={pos.y}
            r={h.kind === "bend" ? 5.5 : 4.5}
            fill={h.kind === "bend" ? "#FF9900" : "#ffffff"}
            stroke="#FF9900"
            strokeWidth={2}
            data-testid={`edge-waypoint-handle-${id}-${idx}`}
            data-waypoint-kind={h.kind}
            style={{ pointerEvents: "all", cursor: "grab" }}
            onPointerDown={(ev) => startHandleDrag(ev, h)}
            onDoubleClick={(ev) => {
              ev.stopPropagation();
              ev.preventDefault();
              cleanupDragRef.current?.();
              setDragPreview(null);
              onSetEdgeWaypoints?.(id, []);
            }}
          />
        );
      })}
      {d.label || (editing && canRename) ? (
        <EdgeLabelRenderer>
          <div
            style={{
              position: "absolute",
              transform: `translate(-50%, -50%) translate(${labelX}px,${labelY}px)`,
              pointerEvents: "none"
            }}
          >
            {editing && canRename ? (
              <Suspense fallback={null}>
                <InlineRenameInput
                  initialValue={d.label ?? ""}
                  ariaLabel={`Rename edge ${id}`}
                  testId={`edge-rename-input-${id}`}
                  className="w-28 text-center text-[10px]"
                  style={{ pointerEvents: "auto" }}
                  onCommit={(next) => {
                    setEditing(false);
                    inlineRename?.onRenameEdge(id, next);
                  }}
                  onCancel={() => setEditing(false)}
                />
              </Suspense>
            ) : (
              <div
                data-edge-label={id}
                data-label-x={labelX}
                data-label-y={labelY}
                onDoubleClick={
                  canRename
                    ? (ev) => {
                        ev.stopPropagation();
                        ev.preventDefault();
                        setEditing(true);
                      }
                    : undefined
                }
                style={{ pointerEvents: canRename ? "auto" : "none" }}
                className={`p2a-drawer rounded-md border px-1.5 py-0.5 text-[10px] font-medium shadow-xs ${canRename ? "cursor-text" : ""}`}
              >
                {d.label}
              </div>
            )}
          </div>
        </EdgeLabelRenderer>
      ) : null}
    </g>
  );
};
