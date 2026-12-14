import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background, BackgroundVariant, ConnectionLineType, ConnectionMode, Controls,
  ReactFlow, SelectionMode, useEdgesState, useNodesState, useReactFlow,
  type Edge as RfEdge, type Node as RfNode
} from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type { CatalogIconEntry, CatalogMetadataResponse, IntPoint, ResolvedTheme, ThemePreset } from "../../api/types";
import type { AlignMode } from "../../canvas/clipboardAlign";
import { findDropTargetContainer } from "../../canvas/containerPresentation";
import type { PinElementTarget, QuickConnectDirection } from "../../canvas/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/topologyPatchBuilder";
import {
  buildContainerBoxes,
  CATALOG_DRAG_MIME,
  computeMultiReparentMoves,
  resolveContainerDisplayName,
  type NodeReparentMove
} from "../../canvas/viewportInteraction";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import { useViewportControls } from "../../hooks/useViewportControls";
import { AwsAnnotationNode, AwsContainerNode, AwsServiceNode, CanvasQuickConnectContext, OrthogonalRustEdge } from "./CanvasNodes";
import { CanvasEdgeSelectContext } from "./canvasContext";
import type { CanvasPreviewOverlay } from "./CanvasPreviewBanner";
import { CanvasEdgeRouteContext } from "./OrthogonalRustEdge";
import type { QuickConnectAnchor } from "./QuickConnectPicker";

const QuickConnectPicker = React.lazy(() => import("./QuickConnectPicker"));
const SelectionAlignBar = React.lazy(() => import("./SelectionAlignBar"));
const CanvasMiniMap = React.lazy(() => import("./CanvasMiniMap"));
const CanvasPreviewBanner = React.lazy(() =>
  import("./CanvasPreviewBanner").then((m) => ({ default: m.CanvasPreviewBanner }))
);

export type { CanvasPreviewOverlay };

const NODE_TYPES = { awsContainer: AwsContainerNode, awsService: AwsServiceNode, awsAnnotation: AwsAnnotationNode };
const EDGE_TYPES = { orthogonalRust: OrthogonalRustEdge };
const FIT_VIEW_OPTIONS = { padding: { top: "48px", right: "56px", bottom: "56px", left: "92px" } } as const;
const SNAP_GRID: [number, number] = [20, 20];
const PRO_OPTIONS = { hideAttribution: true } as const;
const CONNECTION_LINE_STYLE: React.CSSProperties = { stroke: "#FF9900", strokeWidth: 2, strokeDasharray: "5 4" };

const rfTypeToElementType = (t?: string): "container" | "node" | "annotation" =>
  t === "awsContainer" ? "container" : t === "awsAnnotation" ? "annotation" : "node";

function toNodeBox(n: RfNode) {
  return { x: n.position.x, y: n.position.y, w: Number(n.width ?? n.style?.width ?? 64), h: Number(n.height ?? n.style?.height ?? 64) };
}
const toPinTargets = (nodes: RfNode[]): PinElementTarget[] =>
  nodes.map((n) => ({ type: rfTypeToElementType(n.type), id: n.id, x: n.position.x, y: n.position.y }));

export interface CanvasViewportProps {
  api: CatalogApiPort;
  catalogEntries: CatalogIconEntry[];
  catalogMetadata: CatalogMetadataResponse | null;
  catalogMode?: string;
  rfNodes: RfNode[];
  rfEdges: RfEdge[];
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
  fitSignal: number;
  showMiniMap: boolean;
  snapToGrid?: boolean;
  selectedId: string | null;
  bottleneckCount?: number;
  topologyFingerprint?: string;
  previewOverlay?: CanvasPreviewOverlay;
  viewportCenterRef?: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  viewportFocusRef?: React.MutableRefObject<((x: number, y: number) => void) | null>;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElements: (items: PinElementTarget[]) => void;
  onMoveNodeParent?: (nodeId: string, newParentId: string | null, pinPosition?: { x: number; y: number }) => void;
  onReparentNodes?: (moves: NodeReparentMove[]) => void;
  onDropCatalogEntry?: (entry: CatalogIconEntry, parentId: string | null, position: { x: number; y: number }) => void;
  onDropFile?: (file: File) => void;
  onClearBottlenecks?: () => void;
  onDeleteElements: (items: DeleteElementTarget[]) => void;
  onSetEdgeWaypoints?: (edgeId: string, waypoints: IntPoint[]) => void;
  onAlignSelected?: (selectedIds: string[], mode: AlignMode) => void;
  onCopySelected?: (selectedIds: string[]) => void;
  onPasteClipboard?: () => void;
  onDuplicateSelected?: (selectedIds: string[]) => void;
  onQuickConnectService?: (sourceNodeId: string, direction: QuickConnectDirection, entry: CatalogIconEntry) => void;
  onConnectNodes?: (sourceNodeId: string, targetNodeId: string) => void;
}

export const CanvasViewport: React.FC<CanvasViewportProps> = ({
  api, catalogEntries, catalogMetadata, catalogMode = "metadata-only", rfNodes, rfEdges, theme, resolvedTheme,
  fitSignal, showMiniMap, snapToGrid = false, selectedId, bottleneckCount = 0, topologyFingerprint,
  previewOverlay, viewportCenterRef, viewportFocusRef, onSelect, onPinElements,
  onMoveNodeParent, onReparentNodes, onDropCatalogEntry, onDropFile, onClearBottlenecks,
  onDeleteElements, onSetEdgeWaypoints, onAlignSelected,
  onCopySelected, onPasteClipboard, onDuplicateSelected, onQuickConnectService, onConnectNodes
}) => {
  const [nodes, setNodes, onNodesChange] = useNodesState<RfNode>(rfNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState<RfEdge>(rfEdges);
  const [dropTargetId, setDropTargetId] = useState<string | null>(null);
  const [quickConnectAnchor, setQuickConnectAnchor] = useState<QuickConnectAnchor | null>(null);
  const [containerSize, setContainerSize] = useState({ width: 1000, height: 700 });
  const [zoomPct, setZoomPct] = useState(100);
  const [trackpadMode, setTrackpadMode] = useState(false);
  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  const { fitView, getViewport, setCenter, setViewport, zoomIn, zoomOut, screenToFlowPosition } = useReactFlow();

  useEffect(() => {
    if (!viewportFocusRef) return undefined;
    viewportFocusRef.current = (x, y) => void setCenter(x, y, { zoom: Math.max(getViewport().zoom, 1), duration: 200 });
    return () => { viewportFocusRef.current = null; };
  }, [viewportFocusRef, setCenter, getViewport]);

  useEffect(() => {
    if (!viewportCenterRef) return undefined;
    viewportCenterRef.current = () => {
      const box = canvasWrapRef.current?.getBoundingClientRect();
      if (box && box.width > 0 && box.height > 0) {
        const pt = screenToFlowPosition({ x: box.left + box.width / 2, y: box.top + box.height / 2 });
        return { x: Math.round(pt.x), y: Math.round(pt.y) };
      }
      const { x, y, zoom } = getViewport(), z = zoom || 1;
      return { x: Math.round((480 - x) / z), y: Math.round((320 - y) / z) };
    };
    return () => { viewportCenterRef.current = null; };
  }, [viewportCenterRef, screenToFlowPosition, getViewport]);

  useEffect(() => {
    const merge = <T extends { id: string; selected?: boolean }>(prev: T[], next: T[]) => {
      const sel = new Set(prev.filter((x) => x.selected).map((x) => x.id));
      return next.map((x) => ({ ...x, selected: sel.has(x.id) }));
    };
    setNodes((p) => merge(p, rfNodes));
    setEdges((p) => merge(p, rfEdges));
  }, [rfNodes, rfEdges, setNodes, setEdges]);

  const lastExternalSelectedRef = useRef<string | null>(null);
  useEffect(() => {
    if (selectedId === lastExternalSelectedRef.current) return;
    lastExternalSelectedRef.current = selectedId;
    if (!selectedId) return;
    const apply = <T extends { id: string; selected?: boolean }>(prev: T[]) =>
      prev.some((x) => x.id === selectedId && x.selected) && prev.filter((x) => x.selected).length === 1
        ? prev
        : prev.map((x) => ({ ...x, selected: x.id === selectedId }));
    setNodes(apply);
    setEdges(apply);
  }, [selectedId, setNodes, setEdges]);

  const lastAppliedFitSignalRef = useRef(0);
  const lastPreviewFitRef = useRef("");
  const previewFitKey = previewOverlay?.active ? (previewOverlay.activePreviewPageId || "_") : "";
  useEffect(() => {
    if (!previewFitKey || !rfNodes.length) lastPreviewFitRef.current = "";
    const bySig = fitSignal > 0 && fitSignal !== lastAppliedFitSignalRef.current;
    const byPrev = Boolean(previewFitKey && previewFitKey !== lastPreviewFitRef.current);
    if (rfNodes.length > 0 && (bySig || byPrev)) {
      if (bySig) lastAppliedFitSignalRef.current = fitSignal;
      if (byPrev) lastPreviewFitRef.current = previewFitKey;
      const t = setTimeout(() => void fitView({ ...FIT_VIEW_OPTIONS, duration: 0 }), 50);
      return () => clearTimeout(t);
    }
  }, [fitSignal, previewFitKey, rfNodes.length, fitView]);

  const previewActive = Boolean(previewOverlay?.active);
  const nodesRef = useRef(nodes);
  nodesRef.current = nodes;
  const cachedContainerBoxesRef = useRef<ReturnType<typeof buildContainerBoxes>>([]);
  const renderedNodes = useMemo(
    () => (dropTargetId ? nodes.map((n) => (n.id === dropTargetId ? { ...n, className: "p2a-ring outline-amber-500 rounded-lg" } : n)) : nodes),
    [nodes, dropTargetId]
  );
  const selectedNodeIds = useMemo(() => nodes.filter((n) => n.selected).map((n) => n.id), [nodes]);
  const selectedIdsRef = useRef<string[]>([]);
  selectedIdsRef.current = selectedNodeIds;

  const { panningActive, spaceHeld, panHandlers } = useViewportControls({
    previewActive, nodesRef, selectedIdsRef, setNodes, getViewport, setViewport,
    zoomIn, zoomOut, onPinElements, onCopySelected, onPasteClipboard, onDuplicateSelected
  });

  const openQuickConnectPicker = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => {
      const box = canvasWrapRef.current?.getBoundingClientRect();
      if (box) setContainerSize({ width: box.width, height: box.height });
      setQuickConnectAnchor({
        sourceNodeId, direction,
        x: box ? anchorRect.left + anchorRect.width / 2 - box.left : anchorRect.left,
        y: box ? anchorRect.top + anchorRect.height / 2 - box.top : anchorRect.top
      });
    },
    []
  );
  const edgeRouteCtxValue = useMemo(() => (!previewActive && onSetEdgeWaypoints ? onSetEdgeWaypoints : null), [previewActive, onSetEdgeWaypoints]);
  const selectEdgeFromLabel = useCallback((edgeId: string) => {
    lastExternalSelectedRef.current = edgeId;
    setNodes((prev) => prev.map((n) => (n.selected ? { ...n, selected: false } : n)));
    setEdges((prev) => prev.map((e) => ({ ...e, selected: e.id === edgeId })));
    onSelect({ type: "edge", id: edgeId });
  }, [onSelect, setNodes, setEdges]);
  const handleSelectionChange = useCallback(
    ({ nodes: sn, edges: se }: { nodes: RfNode[]; edges: RfEdge[] }) => {
      if (sn.length === 1 && se.length === 0 && lastExternalSelectedRef.current !== sn[0].id) {
        lastExternalSelectedRef.current = sn[0].id;
        onSelect({ type: rfTypeToElementType(sn[0].type), id: sn[0].id });
      } else if (se.length === 1 && sn.length === 0 && lastExternalSelectedRef.current !== se[0].id) {
        lastExternalSelectedRef.current = se[0].id;
        onSelect({ type: "edge", id: se[0].id });
      }
    },
    [onSelect]
  );
  const quickConnectCtxValue = useMemo(
    () => (!previewActive && onQuickConnectService ? { activeNodeId: quickConnectAnchor?.sourceNodeId ?? null, openPicker: openQuickConnectPicker } : null),
    [previewActive, onQuickConnectService, quickConnectAnchor?.sourceNodeId, openQuickConnectPicker]
  );

  const isLight = resolvedTheme === "light";
  const bgHex = isLight ? "#f8fafc" : theme === "dark" ? "#061124" : "#0b1a30";
  const rfStyle = useMemo(
    () => ({ colorScheme: resolvedTheme, backgroundColor: bgHex, "--xy-background-color": bgHex }) as React.CSSProperties,
    [resolvedTheme, bgHex]
  );
  const minimapMaskColor = isLight ? "rgba(241, 245, 249, 0.7)" : "rgba(6, 17, 36, 0.72)";

  const dropTargetAtClient = (clientX: number, clientY: number) => {
    const pt = screenToFlowPosition({ x: clientX, y: clientY });
    const pos = { x: Math.round(pt.x - 32), y: Math.round(pt.y - 32) };
    return { pos, parentId: findDropTargetContainer({ ...pos, w: 64, h: 64 }, buildContainerBoxes(nodesRef.current)) };
  };

  const handleDragOver = (ev: React.DragEvent<HTMLDivElement>) => {
    const types = Array.from(ev.dataTransfer.types ?? []);
    if (!types.includes(CATALOG_DRAG_MIME) && !types.includes("Files")) return;
    ev.preventDefault();
    ev.dataTransfer.dropEffect = "copy";
    if (!previewActive && types.includes(CATALOG_DRAG_MIME)) {
      const { parentId } = dropTargetAtClient(ev.clientX, ev.clientY);
      setDropTargetId((p) => (p === parentId ? p : parentId));
    }
  };
  const handleDrop = (ev: React.DragEvent<HTMLDivElement>) => {
    setDropTargetId(null);
    const rawCatalog = ev.dataTransfer.getData(CATALOG_DRAG_MIME);
    if (rawCatalog && !previewActive && onDropCatalogEntry) {
      ev.preventDefault();
      try {
        const entry = JSON.parse(rawCatalog) as CatalogIconEntry;
        const { pos, parentId } = dropTargetAtClient(ev.clientX, ev.clientY);
        onDropCatalogEntry(entry, parentId, pos);
      } catch { /* ignore malformed drag payload */ }
      return;
    }
    const file = ev.dataTransfer.files?.[0];
    if (file && onDropFile) { ev.preventDefault(); onDropFile(file); }
  };
  const dropTargetLabel = useMemo(() => resolveContainerDisplayName(nodes, dropTargetId), [nodes, dropTargetId]);

  return (
    <CanvasQuickConnectContext.Provider value={quickConnectCtxValue}>
      <CanvasEdgeRouteContext.Provider value={edgeRouteCtxValue}>
        <CanvasEdgeSelectContext.Provider value={selectEdgeFromLabel}>
        <div
          ref={canvasWrapRef}
          className={`relative h-full w-full ${panningActive ? "cursor-grabbing" : spaceHeld ? "cursor-grab" : ""}`}
          style={{ backgroundColor: bgHex, colorScheme: resolvedTheme }}
          data-testid="architecture-canvas" data-canvas-theme={theme}
          data-snap-to-grid={snapToGrid ? "true" : "false"} data-topology-fingerprint={topologyFingerprint ?? ""}
          onDragOver={handleDragOver} onDragLeave={() => setDropTargetId(null)} onDrop={handleDrop}
          {...panHandlers} onPointerCancelCapture={panHandlers.onPointerUpCapture}
        >
        <ReactFlow
          style={rfStyle}
          nodes={renderedNodes} edges={edges} nodeTypes={NODE_TYPES} edgeTypes={EDGE_TYPES}
          onNodesChange={onNodesChange} onEdgesChange={onEdgesChange} onSelectionChange={handleSelectionChange}
          nodesDraggable={!spaceHeld && !previewActive}
          onlyRenderVisibleElements={nodes.length >= 40} snapToGrid={snapToGrid} snapGrid={SNAP_GRID} selectionOnDrag={!spaceHeld} selectionMode={SelectionMode.Full}
          autoPanOnNodeDrag={false} autoPanOnConnect={false} elevateNodesOnSelect={false} elevateEdgesOnSelect={false}
          connectionMode={ConnectionMode.Loose} connectionLineType={ConnectionLineType.SmoothStep}
          connectionLineStyle={CONNECTION_LINE_STYLE}
          onConnect={({ source, target }) => {
            if (!previewActive && source && target && source !== target) { setQuickConnectAnchor(null); onConnectNodes?.(source, target); }
          }}
          panOnDrag={spaceHeld ? [0, 1] : [1]} panOnScroll={trackpadMode} zoomOnScroll={!trackpadMode} zoomOnPinch
          onMove={(_ev, vp) => setZoomPct(Math.round(vp.zoom * 100))}
          deleteKeyCode={previewActive ? null : ["Backspace", "Delete"]} selectionKeyCode={null} multiSelectionKeyCode={["Shift", "Control", "Meta"]}
          onDelete={({ nodes: dn, edges: de }) => {
            if (previewActive) return;
            const targets: DeleteElementTarget[] = [
              ...dn.map((n) => ({ type: rfTypeToElementType(n.type), id: n.id })),
              ...de.map((e) => ({ type: "edge" as const, id: e.id }))
            ];
            if (targets.length) onDeleteElements(targets);
          }}
          onNodeClick={(ev, n) => { if (!ev.shiftKey) { lastExternalSelectedRef.current = n.id; onSelect({ type: rfTypeToElementType(n.type), id: n.id }); } }}
          onEdgeClick={(_ev, e) => { lastExternalSelectedRef.current = e.id; onSelect({ type: "edge", id: e.id }); }}
          onPaneClick={() => { lastExternalSelectedRef.current = null; setQuickConnectAnchor(null); onSelect(null); }}
          onNodeDragStart={() => { cachedContainerBoxesRef.current = buildContainerBoxes(nodesRef.current); }}
          onNodeDrag={(_ev, n) => { if (!previewActive && n.type === "awsService") { const hit = findDropTargetContainer(toNodeBox(n), cachedContainerBoxesRef.current); setDropTargetId((p) => (p === hit ? p : hit)); } }}
          onNodeDragStop={(_ev, n, dragged) => {
            setDropTargetId(null);
            if (previewActive) return;
            const boxes = cachedContainerBoxesRef.current.length ? cachedContainerBoxesRef.current : buildContainerBoxes(nodesRef.current);
            const dragList = dragged?.length ? dragged : [n];
            const moves = computeMultiReparentMoves(dragList, boxes);
            if (moves.length === 1 && onMoveNodeParent && dragList.length === 1) onMoveNodeParent(moves[0].id, moves[0].parent, moves[0].position);
            else if (moves.length > 0 && onReparentNodes) onReparentNodes(moves);
            else onPinElements(toPinTargets(dragList));
          }}
          onSelectionDragStop={(_ev, dragged) => { if (!previewActive && dragged.length) onPinElements(toPinTargets(dragged)); }}
          fitView fitViewOptions={FIT_VIEW_OPTIONS} minZoom={0.2} maxZoom={2.5} proOptions={PRO_OPTIONS}
        >
          <Background variant={BackgroundVariant.Dots} bgColor={bgHex} gap={20} size={1.4} color={isLight ? "#1e293b" : "rgba(255, 255, 255, 0.36)"} />
          <Controls position="bottom-right" fitViewOptions={FIT_VIEW_OPTIONS} />
          {showMiniMap ? <Suspense fallback={null}><CanvasMiniMap maskColor={minimapMaskColor} /></Suspense> : null}
        </ReactFlow>

        <div className="pointer-events-auto absolute bottom-3 left-16 z-20 flex items-center gap-1.5">
          <span data-testid="canvas-zoom-pct" className="p2a-drawer p2a-sh rounded border px-2 py-0.5 font-mono p2a-xs p2a-sub">
            {zoomPct}%
          </span>
          <button
            type="button"
            data-testid="canvas-trackpad-toggle"
            aria-pressed={trackpadMode}
            onClick={() => setTrackpadMode((v) => !v)}
            title="Toggle Trackpad 2-finger Pan + Pinch Zoom"
            className={`p2a-sh rounded border px-2 py-0.5 p2a-xs font-medium ${trackpadMode ? "p2a-btn-accent" : "p2a-drawer p2a-sub"}`}
          >
            Trackpad
          </button>
          {bottleneckCount > 0 && onClearBottlenecks ? (
            <button
              type="button"
              data-testid="clear-highlighted-nodes-pill"
              onClick={onClearBottlenecks}
              className="p2a-sh rounded-full bg-red-600 px-2 py-0.5 p2a-xs font-semibold text-white hover:bg-red-700"
            >
              Clear Highlighted Nodes ({bottleneckCount})
            </button>
          ) : null}
        </div>

        {dropTargetLabel && !previewActive ? (
          <div data-testid="drop-target-pill" style={{ transform: "translateX(-50%)" }} className="p2a-btn-accent p2a-sh pointer-events-none absolute top-3 left-1/2 z-30 rounded-full border px-3 py-1 p2a-sm font-semibold">
            Drop into {dropTargetLabel}
          </div>
        ) : null}

        {previewActive && previewOverlay ? (
          <Suspense fallback={null}>
            <CanvasPreviewBanner overlay={previewOverlay} />
          </Suspense>
        ) : null}

        {!previewActive && selectedNodeIds.length >= 2 && onAlignSelected ? (
          <Suspense fallback={null}>
            <SelectionAlignBar
              selectedCount={selectedNodeIds.length}
              onAlign={(mode) => onAlignSelected(selectedNodeIds, mode)}
              onDuplicate={onDuplicateSelected ? () => onDuplicateSelected(selectedNodeIds) : undefined}
            />
          </Suspense>
        ) : null}

        {!previewActive && quickConnectAnchor && onQuickConnectService ? (
          <Suspense fallback={null}>
            <QuickConnectPicker
              api={api}
              catalogEntries={catalogEntries}
              catalogMetadata={catalogMetadata}
              catalogMode={catalogMode}
              anchor={quickConnectAnchor}
              containerSize={containerSize}
              onClose={() => setQuickConnectAnchor(null)}
              onSelect={(entry) => {
                const target = quickConnectAnchor;
                setQuickConnectAnchor(null);
                onQuickConnectService(target.sourceNodeId, target.direction, entry);
              }}
            />
          </Suspense>
        ) : null}
        </div>
        </CanvasEdgeSelectContext.Provider>
      </CanvasEdgeRouteContext.Provider>
    </CanvasQuickConnectContext.Provider>
  );
};
