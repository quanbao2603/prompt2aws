/**
 * Rust-authoritative orthogonal edge component (`P0-8`) with selected-edge waypoint editing.
 *
 * Renders the exact SVG `<path>` from Rust `EdgeRoute.points`, exact arrowheads from
 * Rust start/end segment tangents, and positions the edge label at Rust `EdgeRoute.label_rect`.
 * When `selected` and `onSetEdgeWaypoints` is active in `CanvasInteractionContext`, renders
 * draggable 10px-snapped waypoint handles emitting a single `SetEdgeRoute` on `pointerup`
 * (double-click clears).
 */

import React, { Suspense, useContext, useEffect, useMemo, useRef, useState } from "react";
import {
  BaseEdge,
  EdgeLabelRenderer,
  getSmoothStepPath,
  Position,
  useInternalNode,
  useReactFlow,
  type EdgeProps
} from "@xyflow/react";

import type { IntPoint } from "../../../api/types";
import { computeEdgeHandles, type EdgeWaypointHandle } from "../../../canvas/edgeHandles";
import {
  buildStyledRustEdgeSvgPath,
  computeDragFallbackRoute,
  computeRustEdgeLabelCenter,
  computeStyledEdgeArrows,
  normalizeOrthogonalPoints,
  type ArrowTransform,
  type EdgeSide
} from "../../../canvas/rustEdgePath";
import type { OrthogonalRustEdgeData } from "../../../canvas/viewModel";
import { CanvasInteractionContext, CanvasSelectionContext, memoPropsEqual } from "../canvasContext";

const InlineRenameInput = React.lazy(() =>
  import("../controls/InlineRenameInput").then((m) => ({ default: m.InlineRenameInput }))
);

const stopEvt = (ev: React.SyntheticEvent) => { ev.stopPropagation(); ev.preventDefault(); };

const SIDE_TO_POS: Record<EdgeSide, Position> = { top: Position.Top, right: Position.Right, bottom: Position.Bottom, left: Position.Left };
const ENTRY_ANGLE: Record<EdgeSide, number> = { left: 0, right: 180, top: 90, bottom: -90 };
const pullBack = (x: number, y: number, s: EdgeSide) => ({
  x: x + (s === "left" ? -3 : s === "right" ? 3 : 0),
  y: y + (s === "top" ? -3 : s === "bottom" ? 3 : 0)
});
const rfPosToSide = (p?: Position): EdgeSide =>
  p === Position.Top ? "top" : p === Position.Right ? "right" : p === Position.Bottom ? "bottom" : "left";

interface DragPreviewState {
  handleKey: string;
  handlePos: IntPoint;
  waypoints: IntPoint[];
  points: IntPoint[];
}

const OrthogonalRustEdgeInner: React.FC<EdgeProps> = ({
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
  const { resolvedTheme, animateEdges, playback, onSetEdgeWaypoints, inlineRename } = useContext(CanvasInteractionContext);
  const { onSelectEdge } = useContext(CanvasSelectionContext);
  const { screenToFlowPosition } = useReactFlow();
  const isDark = resolvedTheme === "dark";
  const [editing, setEditing] = useState(false);
  const canRename = Boolean(inlineRename && !inlineRename.disabled);

  const [dragPreview, setDragPreview] = useState<DragPreviewState | null>(null);
  const cleanupDragRef = useRef<(() => void) | null>(null);
  const wpModRef = useRef<typeof import("../../../canvas/patches/edgeWaypointBuilder") | null>(null);

  useEffect(() => {
    if (selected && !wpModRef.current) {
      void import("../../../canvas/patches/edgeWaypointBuilder").then((m) => { wpModRef.current = m; });
    }
  }, [selected]);
  useEffect(() => () => cleanupDragRef.current?.(), []);

  const direction = (d.direction ?? "one_way").toLowerCase();
  const showEndArrow = direction !== "none";
  const showStartArrow = direction === "bidirectional";
  const isEndpointDragging = Boolean(srcNode?.dragging || tgtNode?.dragging);
  const normalizedRustPoints = useMemo(
    () => (Array.isArray(d.points) && d.points.length >= 2 ? normalizeOrthogonalPoints(d.points) : []),
    [d.points]
  );
  const useRustRoute = !isEndpointDragging && normalizedRustPoints.length >= 2;
  const activePoints = dragPreview ? dragPreview.points : normalizedRustPoints;
  const labelRectForMemo = dragPreview ? null : d.labelRect;

  const rustGeo = useMemo(() => {
    if (!useRustRoute || activePoints.length < 2) return null;
    const edgePath = buildStyledRustEdgeSvgPath(activePoints, d.routingStyle, {
      cornerRadius: 8,
      startPullback: showStartArrow ? 3 : 0,
      endPullback: showEndArrow ? 3 : 0
    });
    const { startArrow, endArrow } = computeStyledEdgeArrows(activePoints, d.routingStyle);
    const { x: labelX, y: labelY } = computeRustEdgeLabelCenter(activePoints, labelRectForMemo);
    return { edgePath, labelX, labelY, endArrow, startArrow };
  }, [useRustRoute, activePoints, d.routingStyle, showStartArrow, showEndArrow, labelRectForMemo]);

  let edgePath: string;
  let labelX: number;
  let labelY: number;
  let endArrow: ArrowTransform;
  let startArrow: ArrowTransform;

  if (rustGeo) {
    ({ edgePath, labelX, labelY, endArrow, startArrow } = rustGeo);
  } else {
    const box = (n: typeof srcNode) => ({
      p: n?.internals?.positionAbsolute, w: n?.measured?.width ?? n?.width ?? 0, h: n?.measured?.height ?? n?.height ?? 0
    });
    const s = box(srcNode), t = box(tgtNode);
    let srcSide = rfPosToSide(sourcePosition), tgtSide = rfPosToSide(targetPosition);
    let eSrcX = sourceX, eSrcY = sourceY, eTgtX = targetX, eTgtY = targetY;

    if (s.p && t.p && s.w > 0 && s.h > 0 && t.w > 0 && t.h > 0) {
      ({ srcSide, tgtSide, srcX: eSrcX, srcY: eSrcY, tgtX: eTgtX, tgtY: eTgtY } = computeDragFallbackRoute(
        { x: s.p.x, y: s.p.y, w: s.w, h: s.h, isService: srcNode?.type === "awsService" },
        { x: t.p.x, y: t.p.y, w: t.w, h: t.h, isService: tgtNode?.type === "awsService" }
      ));
    }
    const pStart = showStartArrow ? pullBack(eSrcX, eSrcY, srcSide) : { x: eSrcX, y: eSrcY };
    const pEnd = showEndArrow ? pullBack(eTgtX, eTgtY, tgtSide) : { x: eTgtX, y: eTgtY };
    [edgePath, labelX, labelY] = getSmoothStepPath({
      sourceX: pStart.x, sourceY: pStart.y, sourcePosition: SIDE_TO_POS[srcSide],
      targetX: pEnd.x, targetY: pEnd.y, targetPosition: SIDE_TO_POS[tgtSide],
      borderRadius: d.routingStyle === "orthogonal" ? 0 : 12, offset: 24
    });
    endArrow = { x: eTgtX, y: eTgtY, angleDeg: ENTRY_ANGLE[tgtSide] };
    startArrow = { x: eSrcX, y: eSrcY, angleDeg: ENTRY_ANGLE[srcSide] };
  }

  const startHandleDrag = (ev: React.PointerEvent<SVGCircleElement>, handle: EdgeWaypointHandle) => {
    if (!onSetEdgeWaypoints || !useRustRoute || ev.button !== 0) return;
    stopEvt(ev);
    cleanupDragRef.current?.();
    const attach = (m: typeof import("../../../canvas/patches/edgeWaypointBuilder")) =>
      m.attachEdgeWaypointDrag({
        handle, startClientX: ev.clientX, startClientY: ev.clientY, basePoints: normalizedRustPoints,
        screenToFlow: screenToFlowPosition, onPreview: setDragPreview,
        onCommit: (wps) => onSetEdgeWaypoints(id, wps), onCleanupRef: cleanupDragRef
      });
    if (wpModRef.current) attach(wpModRef.current);
    else void import("../../../canvas/patches/edgeWaypointBuilder").then((m) => { wpModRef.current = m; attach(m); });
  };

  const showHandles = Boolean(selected && useRustRoute && onSetEdgeWaypoints);
  const handles = useMemo(
    () => (showHandles ? computeEdgeHandles(normalizedRustPoints) : []),
    [showHandles, normalizedRustPoints]
  );
  const isPreviewAdded = d.previewStatus === "added";
  const styleObj = typeof d.style === "object" && d.style !== null ? d.style : null;
  const isPlaybackActive = Boolean(playback?.active && playback.playing);
  const trafficMetric = playback?.edgeMetrics.get(id);
  const srcKilled = Boolean(playback?.killedNodeIds.has(source));
  const tgtKilled = Boolean(playback?.killedNodeIds.has(target));
  const isDeadTraffic = Boolean(
    playback?.active &&
      (srcKilled || trafficMetric?.severity === "dead" || trafficMetric?.packetCount === 0)
  );
  const isAnimated = !isDeadTraffic && (isPreviewAdded || Boolean(styleObj?.animated) || animateEdges || isPlaybackActive);
  const isDashed = isPreviewAdded || isDeadTraffic || Boolean(styleObj?.dashed) || d.style === "dashed" || ["async", "event", "event_trigger", "publishes"].includes(d.relation ?? "");
  const strokeColor = isDeadTraffic
    ? isDark
      ? "#64748b"
      : "#94a3b8"
    : isPreviewAdded
      ? isDark
        ? "#34d399"
        : "#10b981"
      : selected
        ? "#FF9900"
        : isDark
          ? "#94a3b8"
          : "#475569";
  const packetSeverity = srcKilled || tgtKilled || trafficMetric?.severity === "error"
    ? "error"
    : trafficMetric?.severity === "slow"
      ? "slow"
      : "ok";
  const packetColor = packetSeverity === "error" ? "#f87171" : packetSeverity === "slow" ? "#fbbf24" : "#34d399";
  const packetDurSec = trafficMetric?.speedSec ?? 1.6;
  const packetCount = isDeadTraffic ? 0 : (trafficMetric?.packetCount ?? 1);
  const displayLines =
    Array.isArray(d.labelLines) && d.labelLines.length > 0
      ? d.labelLines
      : d.label?.trim()
        ? [d.label.trim()]
        : [];
  const rustChipRect = useRustRoute && !dragPreview && d.labelRect && d.labelRect.w > 0 && d.labelRect.h > 0 ? d.labelRect : null;
  const fullTip = [d.label?.trim(), d.description?.trim()].filter(Boolean).join(" — ") || undefined;

  return (
    <g
      data-route-source={useRustRoute ? "rust" : "drag-fallback"}
      data-routing-style={d.routingStyle ?? "default"}
      data-edge-direction={direction}
      data-edge-dashed={isDashed ? "true" : "false"}
      data-edge-animated={isAnimated ? "true" : "false"}
      data-traffic-severity={isDeadTraffic ? "dead" : undefined}
    >
      <BaseEdge
        id={id}
        path={edgePath}
        className={isAnimated ? "p2a-edge-animated" : undefined}
        style={{
          stroke: strokeColor,
          strokeWidth: isPreviewAdded || selected || styleObj?.emphasis === "primary" ? 2.4 : 1.85,
          strokeLinecap: "round",
          strokeLinejoin: "round",
          strokeDasharray: isDeadTraffic ? "4 4" : isDashed || isAnimated ? "6 4" : undefined,
          opacity: isDeadTraffic ? 0.35 : styleObj?.emphasis === "muted" ? 0.65 : undefined
        }}
      />
      {isPlaybackActive && !isDeadTraffic && packetCount > 0 && edgePath ? (
        <g data-testid={`edge-traffic-packets-${id}`} data-traffic-severity={packetSeverity} style={{ pointerEvents: "none" }}>
          {Array.from({ length: packetCount }, (_, idx) => (
            <circle
              key={idx}
              r={3.5}
              fill={packetColor}
              stroke={isDark ? "#020617" : "#ffffff"}
              strokeWidth={0.8}
            >
              <animateMotion
                dur={`${packetDurSec}s`}
                begin={`${idx * (packetDurSec / 2)}s`}
                repeatCount="indefinite"
                path={edgePath}
              />
            </circle>
          ))}
        </g>
      ) : null}
      {canRename ? (
        <path
          d={edgePath}
          fill="none"
          stroke="transparent"
          strokeWidth={12}
          data-testid={`edge-rename-hit-${id}`}
          style={{ pointerEvents: "stroke", cursor: "pointer" }}
          onDoubleClick={(ev) => { stopEvt(ev); setEditing(true); }}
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
              stopEvt(ev);
              cleanupDragRef.current?.();
              setDragPreview(null);
              onSetEdgeWaypoints?.(id, []);
            }}
          />
        );
      })}
      {displayLines.length > 0 || (editing && canRename) ? (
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
                  className="w-28 text-center p2a-xs"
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
                data-label-truncated={d.labelTruncated ? "true" : "false"}
                data-selected={selected ? "true" : undefined}
                role={onSelectEdge ? "button" : undefined}
                tabIndex={onSelectEdge ? 0 : undefined}
                aria-label={fullTip ? `Edge ${id}: ${fullTip}` : `Edge ${id}`}
                title={fullTip}
              onClick={onSelectEdge ? (ev) => { ev.stopPropagation(); onSelectEdge(id); } : undefined}
              onKeyDown={onSelectEdge ? (ev) => { if (ev.key === "Enter" || ev.key === " ") { stopEvt(ev); onSelectEdge(id); } } : undefined}
              onDoubleClick={canRename ? (ev) => { stopEvt(ev); setEditing(true); } : undefined}
              style={{ pointerEvents: canRename || onSelectEdge ? "auto" : "none", ...(rustChipRect ? { width: rustChipRect.w, height: rustChipRect.h } : {}) }}
              className={`p2a-drawer ${rustChipRect ? "p2a-edge-chip" : "p2a-sh rounded-md border px-1.5 py-0.5 p2a-xs font-medium"} ${canRename ? "cursor-text" : rustChipRect && onSelectEdge ? "cursor-pointer" : ""}`}
            >
              {displayLines.length === 1 ? displayLines[0] : displayLines.map((line, idx) => <span key={idx} className="block whitespace-pre">{line}</span>)}
              </div>
            )}
          </div>
        </EdgeLabelRenderer>
      ) : null}
    </g>
  );
};

export const OrthogonalRustEdge = React.memo(OrthogonalRustEdgeInner, (prev, next) =>
  memoPropsEqual(prev, next) &&
  prev.source === next.source &&
  prev.target === next.target &&
  prev.sourceX === next.sourceX &&
  prev.sourceY === next.sourceY &&
  prev.targetX === next.targetX &&
  prev.targetY === next.targetY &&
  prev.sourcePosition === next.sourcePosition &&
  prev.targetPosition === next.targetPosition
);
