import React, { Suspense, useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import {
  Background, BackgroundVariant, ConnectionLineType, ConnectionMode, Controls,
  ReactFlow, SelectionMode, useEdgesState, useNodesState, useReactFlow,
  type Edge as RfEdge, type Node as RfNode
} from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type { CatalogIconEntry } from "../../api/types";
import type { CollabRemoteCursor } from "../../collab/p2pCollab";
import { findDropTargetContainer } from "../../canvas/containerPresentation";
import type { PinElementTarget, QuickConnectDirection } from "../../canvas/patches/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/patches/topologyPatchBuilder";
import {
  buildContainerBoxes,
  CATALOG_DRAG_MIME,
  computeMultiReparentMoves,
  resolveContainerDisplayName
} from "../../canvas/viewportInteraction";
import type { SelectedElement } from "../../hooks/canvas/useCanvasMutations";
import { useViewportControls } from "../../hooks/canvas/useViewportControls";
import type {
  CanvasCatalogSlice,
  CanvasDisplaySlice,
  CanvasMutationHandlers,
  CanvasViewportRefs
} from "./ArchitectureCanvas";
import { AwsAnnotationNode, AwsContainerNode, AwsServiceNode, OrthogonalRustEdge } from "./nodes/CanvasNodes";
import {
  CanvasInteractionContext,
  CanvasSelectionContext,
  type CanvasInteractionState,
  type CanvasSelectionState
} from "./canvasContext";
import type { CanvasPreviewOverlay } from "./overlays/CanvasPreviewBanner";
import type { QuickConnectAnchor } from "./controls/QuickConnectPicker";

const QuickConnectPicker = React.lazy(() => import("./controls/QuickConnectPicker"));
const SelectionAlignBar = React.lazy(() => import("./controls/SelectionAlignBar"));
const CanvasMiniMap = React.lazy(() => import("./overlays/CanvasMiniMap"));
const AlignmentGuidesOverlay = React.lazy(() => import("./overlays/AlignmentGuidesOverlay"));
const CanvasPreviewBanner = React.lazy(() =>
  import("./overlays/CanvasPreviewBanner").then((m) => ({ default: m.CanvasPreviewBanner }))
);
const RemoteCursorsOverlay = React.lazy(() => import("../collab/RemoteCursorsOverlay"));

export type { CanvasPreviewOverlay };

const NODE_TYPES = { awsContainer: AwsContainerNode, awsService: AwsServiceNode, awsAnnotation: AwsAnnotationNode };
const EDGE_TYPES = { orthogonalRust: OrthogonalRustEdge };
const FIT_VIEW_OPTIONS = { padding: { top: "48px", right: "56px", bottom: "56px", left: "92px" } } as const;
const PRO_OPTIONS = { hideAttribution: true } as const;
const CONNECTION_LINE_STYLE: React.CSSProperties = { stroke: "#FF9900", strokeWidth: 2, strokeDasharray: "5 4" };

const rfTypeToElementType = (t?: string): "container" | "node" | "annotation" =>
  t === "awsContainer" ? "container" : t === "awsAnnotation" ? "annotation" : "node";

function toNodeBox(n: RfNode) {
  return { x: n.position.x, y: n.position.y, w: Number(n.width ?? n.style?.width ?? 64), h: Number(n.height ?? n.style?.height ?? 64) };
}
const toPinTargets = (nodes: RfNode[]): PinElementTarget[] =>
  nodes.map((n) => ({ type: rfTypeToElementType(n.type), id: n.id, x: n.position.x, y: n.position.y }));

export interface CanvasViewportSelectionSlice {
  selectedId: string | null;
  bottleneckCount?: number;
  onSelect: (sel: SelectedElement | null) => void;
  onClearBottlenecks?: () => void;
}

export interface CanvasViewportCollabSlice {
  active?: boolean;
  activePageId?: string;
  remoteCursors?: readonly CollabRemoteCursor[];
  onPointerMove?: (x: number, y: number) => void;
  onPointerLeave?: () => void;
}

export interface CanvasViewportProps {
  api: CatalogApiPort;
  rfNodes: RfNode[];
  rfEdges: RfEdge[];
  catalog: Pick<CanvasCatalogSlice, "entries" | "metadata" | "mode">;
  display: Pick<CanvasDisplaySlice, "fitSignal" | "showMiniMap" | "topologyFingerprint">;
  selection: CanvasViewportSelectionSlice;
  previewOverlay?: CanvasPreviewOverlay;
  viewportRefs?: CanvasViewportRefs;
  mutations: CanvasMutationHandlers;
  collab?: CanvasViewportCollabSlice;
}

export const CanvasViewport: React.FC<CanvasViewportProps> = ({
  api, rfNodes, rfEdges, catalog, display, selection, previewOverlay, viewportRefs, mutations, collab
}) => {
  const parentInteraction = useContext(CanvasInteractionContext);
  const { theme, resolvedTheme } = parentInteraction;
  const { entries: catalogEntries = [], metadata: catalogMetadata = null, mode: catalogMode = "metadata-only" } = catalog;
  const { fitSignal, showMiniMap = false, topologyFingerprint } = display;
  const { selectedId, bottleneckCount = 0, onSelect, onClearBottlenecks } = selection;
  const viewportCenterRef = viewportRefs?.centerRef;
  const viewportFocusRef = viewportRefs?.focusRef;
  const {
    onPinElements, onMoveNodeParent, onReparentNodes, onDropCatalogEntry, onDropFile,
    onDeleteElements, onAlignSelected, onCopySelected, onPasteClipboard,
    onDuplicateSelected, onQuickConnectService, onConnectNodes
  } = mutations;

  const [nodes, setNodes, onNodesChange] = useNodesState<RfNode>(rfNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState<RfEdge>(rfEdges);
  const [dropTargetId, setDropTargetId] = useState<string | null>(null);
  const [dragGuideBox, setDragGuideBox] = useState<{ id: string; x: number; y: number; w: number; h: number } | null>(null);
  const [quickConnectAnchor, setQuickConnectAnchor] = useState<QuickConnectAnchor | null>(null);
  const [containerSize, setContainerSize] = useState({ width: 1000, height: 700 });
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

  const interactionCtxValue = useMemo<CanvasInteractionState>(
    () => ({
      ...parentInteraction,
      openQuickConnectPicker: !previewActive && onQuickConnectService ? openQuickConnectPicker : null
    }),
    [parentInteraction, previewActive, onQuickConnectService, openQuickConnectPicker]
  );
  const selectionCtxValue = useMemo<CanvasSelectionState>(
    () => ({
      selectedId,
      activeQuickConnectNodeId: !previewActive && onQuickConnectService ? (quickConnectAnchor?.sourceNodeId ?? null) : null,
      onSelect,
      onSelectEdge: selectEdgeFromLabel
    }),
    [selectedId, previewActive, onQuickConnectService, quickConnectAnchor?.sourceNodeId, onSelect, selectEdgeFromLabel]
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
    <CanvasInteractionContext.Provider value={interactionCtxValue}>
      <CanvasSelectionContext.Provider value={selectionCtxValue}>
        <div
          ref={canvasWrapRef}
          className={`relative h-full w-full ${panningActive ? "cursor-grabbing" : spaceHeld ? "cursor-grab" : ""}`}
          style={{ backgroundColor: bgHex, colorScheme: resolvedTheme }}
          data-testid="architecture-canvas" data-canvas-theme={theme}
          data-topology-fingerprint={topologyFingerprint ?? ""}
          onDragOver={handleDragOver} onDragLeave={() => { setDropTargetId(null); collab?.onPointerLeave?.(); }} onDrop={handleDrop}
          onPointerMove={(e) => {
            if (!collab?.active || !collab.onPointerMove) return;
            const pt = screenToFlowPosition({ x: e.clientX, y: e.clientY });
            collab.onPointerMove(Math.round(pt.x), Math.round(pt.y));
          }}
          {...panHandlers} onPointerCancelCapture={panHandlers.onPointerUpCapture}
        >
        <ReactFlow
          style={rfStyle}
          nodes={renderedNodes} edges={edges} nodeTypes={NODE_TYPES} edgeTypes={EDGE_TYPES}
          onNodesChange={onNodesChange} onEdgesChange={onEdgesChange} onSelectionChange={handleSelectionChange}
          nodesDraggable={!spaceHeld && !previewActive}
          onlyRenderVisibleElements={nodes.length >= 40} selectionOnDrag={!spaceHeld} selectionMode={SelectionMode.Full}
          autoPanOnNodeDrag={false} autoPanOnConnect={false} elevateNodesOnSelect={false} elevateEdgesOnSelect={false}
          connectionMode={ConnectionMode.Loose} connectionLineType={ConnectionLineType.SmoothStep}
          connectionLineStyle={CONNECTION_LINE_STYLE}
          onConnect={({ source, target }) => {
            if (!previewActive && source && target && source !== target) { setQuickConnectAnchor(null); onConnectNodes?.(source, target); }
          }}
          panOnDrag={spaceHeld ? [0, 1] : [1]} zoomOnScroll zoomOnPinch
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
          onPaneClick={() => { lastExternalSelectedRef.current = null; setQuickConnectAnchor(null); setDragGuideBox(null); onSelect(null); }}
          onNodeDragStart={() => { cachedContainerBoxesRef.current = buildContainerBoxes(nodesRef.current); }}
          onNodeDrag={(_ev, n) => {
            if (!previewActive && n.type === "awsService") {
              const box = toNodeBox(n);
              setDragGuideBox({ id: n.id, ...box });
              const hit = findDropTargetContainer(box, cachedContainerBoxesRef.current);
              setDropTargetId((p) => (p === hit ? p : hit));
            }
          }}
          onNodeDragStop={(_ev, n, dragged) => {
            setDropTargetId(null);
            setDragGuideBox(null);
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
          {dragGuideBox ? (
            <Suspense fallback={null}>
              <AlignmentGuidesOverlay
                dragged={dragGuideBox}
                nodes={nodesRef.current.filter((n) => n.type === "awsService").map((n) => ({ id: n.id, ...toNodeBox(n) }))}
              />
            </Suspense>
          ) : null}
        </ReactFlow>

        {collab?.remoteCursors && collab.remoteCursors.length > 0 ? (
          <Suspense fallback={null}>
            <RemoteCursorsOverlay cursors={collab.remoteCursors} activePageId={collab.activePageId ?? ""} />
          </Suspense>
        ) : null}

        {bottleneckCount > 0 && onClearBottlenecks ? (
          <div className="pointer-events-auto absolute bottom-3 left-16 z-20 flex items-center gap-1.5">
            <button
              type="button"
              data-testid="clear-highlighted-nodes-pill"
              onClick={onClearBottlenecks}
              className="p2a-sh rounded-full bg-red-600 px-2 py-0.5 p2a-xs font-semibold text-white hover:bg-red-700"
            >
              Clear Highlighted Nodes ({bottleneckCount})
            </button>
          </div>
        ) : null}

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
      </CanvasSelectionContext.Provider>
    </CanvasInteractionContext.Provider>
  );
};
