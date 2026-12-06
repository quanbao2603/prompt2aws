import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background, BackgroundVariant, ConnectionLineType, ConnectionMode, Controls, MiniMap,
  ReactFlow, SelectionMode, useEdgesState, useNodesState, useReactFlow,
  type Edge as RfEdge, type Node as RfNode
} from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type { CatalogIconEntry, CatalogMetadataResponse, IntPoint, ResolvedTheme, ThemePreset } from "../../api/types";
import {
  dispatchCanvasClipboardShortcut, findDropTargetContainer,
  type AlignMode, type DeleteElementTarget, type PinElementTarget, type QuickConnectDirection
} from "../../canvas/layoutAdapter";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import { AwsContainerNode, AwsServiceNode, CanvasQuickConnectContext, OrthogonalRustEdge } from "./CanvasNodes";
import { CanvasEdgeRouteContext } from "./OrthogonalRustEdge";
import type { QuickConnectAnchor } from "./QuickConnectPicker";

const QuickConnectPicker = React.lazy(() => import("./QuickConnectPicker"));
const SelectionAlignBar = React.lazy(() => import("./SelectionAlignBar"));

export interface CanvasPreviewOverlay {
  active: boolean;
  summary?: string;
  busy?: boolean;
  onApprove?: () => void;
  onDiscard?: () => void;
}

const NODE_TYPES = { awsContainer: AwsContainerNode, awsService: AwsServiceNode };
const EDGE_TYPES = { orthogonalRust: OrthogonalRustEdge };
const FIT_VIEW_OPTIONS = {
  padding: { top: "48px", right: "56px", bottom: "56px", left: "92px" }
} as const;

function toNodeBox(node: RfNode) {
  return {
    x: node.position.x,
    y: node.position.y,
    w: Number(node.width ?? node.style?.width ?? 64),
    h: Number(node.height ?? node.style?.height ?? 64)
  };
}

function toPinTargets(draggedNodes: RfNode[]): PinElementTarget[] {
  return draggedNodes.map((n) => ({
    type: n.type === "awsContainer" ? "container" : "node",
    id: n.id,
    x: n.position.x,
    y: n.position.y
  }));
}

export interface CanvasViewportProps {
  api: CatalogApiPort;
  catalogEntries: CatalogIconEntry[];
  catalogMetadata: CatalogMetadataResponse | null;
  rfNodes: RfNode[];
  rfEdges: RfEdge[];
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
  fitSignal: number;
  showMiniMap: boolean;
  selectedId: string | null;
  topologyFingerprint?: string;
  previewOverlay?: CanvasPreviewOverlay;
  viewportCenterRef?: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  viewportFocusRef?: React.MutableRefObject<((x: number, y: number) => void) | null>;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElements: (items: PinElementTarget[]) => void;
  onMoveNodeParent?: (
    nodeId: string,
    newParentId: string | null,
    pinPosition?: { x: number; y: number }
  ) => void;
  onDeleteElements: (items: DeleteElementTarget[]) => void;
  onSetEdgeWaypoints?: (edgeId: string, waypoints: IntPoint[]) => void;
  onAlignSelected?: (selectedIds: string[], mode: AlignMode) => void;
  onCopySelected?: (selectedIds: string[]) => void;
  onPasteClipboard?: () => void;
  onDuplicateSelected?: (selectedIds: string[]) => void;
  onQuickConnectService?: (
    sourceNodeId: string,
    direction: QuickConnectDirection,
    entry: CatalogIconEntry
  ) => void;
  onConnectNodes?: (sourceNodeId: string, targetNodeId: string) => void;
}

export const CanvasViewport: React.FC<CanvasViewportProps> = ({
  api,
  catalogEntries,
  catalogMetadata,
  rfNodes,
  rfEdges,
  theme,
  resolvedTheme,
  fitSignal,
  showMiniMap,
  selectedId,
  topologyFingerprint,
  previewOverlay,
  viewportCenterRef,
  viewportFocusRef,
  onSelect,
  onPinElements,
  onMoveNodeParent,
  onDeleteElements,
  onSetEdgeWaypoints,
  onAlignSelected,
  onCopySelected,
  onPasteClipboard,
  onDuplicateSelected,
  onQuickConnectService,
  onConnectNodes
}) => {
  const [nodes, setNodes, onNodesChange] = useNodesState<RfNode>(rfNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState<RfEdge>(rfEdges);
  const [ctrlPanning, setCtrlPanning] = useState(false);
  const [dropTargetId, setDropTargetId] = useState<string | null>(null);
  const [quickConnectAnchor, setQuickConnectAnchor] = useState<QuickConnectAnchor | null>(null);
  const [containerSize, setContainerSize] = useState({ width: 1000, height: 700 });
  const canvasWrapRef = useRef<HTMLDivElement | null>(null);
  const panDragRef = useRef<{
    pointerId: number;
    startClientX: number;
    startClientY: number;
    startVpX: number;
    startVpY: number;
    zoom: number;
  } | null>(null);
  const { fitView, getViewport, setCenter, setViewport, screenToFlowPosition } = useReactFlow();

  useEffect(() => {
    if (!viewportFocusRef) return undefined;
    viewportFocusRef.current = (x: number, y: number) => {
      void setCenter(x, y, { zoom: Math.max(getViewport().zoom, 1), duration: 200 });
    };
    return () => {
      viewportFocusRef.current = null;
    };
  }, [viewportFocusRef, setCenter, getViewport]);

  useEffect(() => {
    if (!viewportCenterRef) return undefined;
    viewportCenterRef.current = () => {
      const box = canvasWrapRef.current?.getBoundingClientRect();
      if (box && box.width > 0 && box.height > 0) {
        const pt = screenToFlowPosition({ x: box.left + box.width / 2, y: box.top + box.height / 2 });
        return { x: Math.round(pt.x), y: Math.round(pt.y) };
      }
      const vp = getViewport();
      return { x: Math.round((480 - vp.x) / (vp.zoom || 1)), y: Math.round((320 - vp.y) / (vp.zoom || 1)) };
    };
    return () => {
      viewportCenterRef.current = null;
    };
  }, [viewportCenterRef, screenToFlowPosition, getViewport]);

  useEffect(() => {
    const mergeSel = <T extends { id: string; selected?: boolean }>(prev: T[], next: T[]) => {
      const sel = new Set(prev.filter((x) => x.selected).map((x) => x.id));
      return next.map((x) => ({ ...x, selected: sel.has(x.id) }));
    };
    setNodes((prev) => mergeSel(prev, rfNodes));
    setEdges((prev) => mergeSel(prev, rfEdges));
  }, [rfNodes, rfEdges, setNodes, setEdges]);

  const lastExternalSelectedRef = useRef<string | null>(null);
  useEffect(() => {
    if (selectedId === lastExternalSelectedRef.current) return;
    lastExternalSelectedRef.current = selectedId;
    if (!selectedId) return;
    const applySel = <T extends { id: string; selected?: boolean }>(prev: T[]) =>
      prev.some((x) => x.id === selectedId && x.selected) && prev.filter((x) => x.selected).length === 1
        ? prev
        : prev.map((x) => ({ ...x, selected: x.id === selectedId }));
    setNodes(applySel);
    setEdges(applySel);
  }, [selectedId, setNodes, setEdges]);

  const lastAppliedFitSignalRef = useRef(0);
  useEffect(() => {
    if (fitSignal > 0 && fitSignal !== lastAppliedFitSignalRef.current && rfNodes.length > 0) {
      lastAppliedFitSignalRef.current = fitSignal;
      const t = setTimeout(() => void fitView({ ...FIT_VIEW_OPTIONS, duration: 0 }), 20);
      return () => clearTimeout(t);
    }
    return undefined;
  }, [fitSignal, rfNodes.length, fitView]);

  const handlePointerDownCapture = (ev: React.PointerEvent<HTMLDivElement>) => {
    if (ev.button === 0 && ev.ctrlKey) {
      ev.preventDefault();
      ev.stopPropagation();
      const vp = getViewport();
      panDragRef.current = {
        pointerId: ev.pointerId,
        startClientX: ev.clientX,
        startClientY: ev.clientY,
        startVpX: vp.x,
        startVpY: vp.y,
        zoom: vp.zoom
      };
      try { ev.currentTarget.setPointerCapture(ev.pointerId); } catch { /* ignore */ }
      setCtrlPanning(true);
    }
  };

  const handlePointerMoveCapture = (ev: React.PointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag) return;
    ev.preventDefault();
    ev.stopPropagation();
    void setViewport(
      { x: drag.startVpX + (ev.clientX - drag.startClientX), y: drag.startVpY + (ev.clientY - drag.startClientY), zoom: drag.zoom },
      { duration: 0 }
    );
  };

  const endCtrlPan = (ev: React.PointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag) return;
    ev.stopPropagation();
    panDragRef.current = null;
    try {
      if (ev.currentTarget.hasPointerCapture(drag.pointerId)) ev.currentTarget.releasePointerCapture(drag.pointerId);
    } catch { /* ignore */ }
    setCtrlPanning(false);
  };

  const openQuickConnectPicker = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => {
      const box = canvasWrapRef.current?.getBoundingClientRect();
      const x = box ? anchorRect.left + anchorRect.width / 2 - box.left : anchorRect.left;
      const y = box ? anchorRect.top + anchorRect.height / 2 - box.top : anchorRect.top;
      if (box) setContainerSize({ width: box.width, height: box.height });
      setQuickConnectAnchor({ sourceNodeId, direction, x, y });
    },
    []
  );

  const previewActive = Boolean(previewOverlay?.active);
  const containerBoxes = useMemo(
    () =>
      nodes
        .filter((n) => n.type === "awsContainer")
        .map((n) => ({
          id: n.id,
          outer_rect: {
            x: n.position.x,
            y: n.position.y,
            w: Number(n.width ?? n.style?.width ?? 240),
            h: Number(n.height ?? n.style?.height ?? 160)
          },
          depth: n.zIndex ?? 1
        })),
    [nodes]
  );
  const renderedNodes = useMemo(
    () =>
      dropTargetId
        ? nodes.map((n) => (n.id === dropTargetId ? { ...n, className: "ring-2 ring-[#FF9900] rounded-xl" } : n))
        : nodes,
    [nodes, dropTargetId]
  );
  const selectedNodeIds = useMemo(() => nodes.filter((n) => n.selected).map((n) => n.id), [nodes]);
  const selectedIdsRef = useRef<string[]>([]);
  selectedIdsRef.current = selectedNodeIds;

  useEffect(() => {
    if (previewActive) return undefined;
    const onKeyDown = (e: KeyboardEvent) =>
      dispatchCanvasClipboardShortcut(e, selectedIdsRef.current, {
        onCopy: onCopySelected,
        onPaste: onPasteClipboard,
        onDuplicate: onDuplicateSelected
      });
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [previewActive, onCopySelected, onPasteClipboard, onDuplicateSelected]);

  const edgeRouteCtxValue = useMemo(
    () => (!previewActive && onSetEdgeWaypoints ? onSetEdgeWaypoints : null),
    [previewActive, onSetEdgeWaypoints]
  );

  const quickConnectCtxValue = useMemo(
    () =>
      !previewActive && onQuickConnectService
        ? { activeNodeId: quickConnectAnchor?.sourceNodeId ?? null, openPicker: openQuickConnectPicker }
        : null,
    [previewActive, onQuickConnectService, quickConnectAnchor?.sourceNodeId, openQuickConnectPicker]
  );

  const isLight = resolvedTheme === "light";
  const bgHex = isLight ? "#f8fafc" : theme === "dark" ? "#061124" : "#0b1a30";
  const dotColor = isLight ? "#1e293b" : "rgba(255, 255, 255, 0.36)";

  return (
    <CanvasQuickConnectContext.Provider value={quickConnectCtxValue}>
      <CanvasEdgeRouteContext.Provider value={edgeRouteCtxValue}>
        <div
          ref={canvasWrapRef}
          className={`relative h-full w-full ${ctrlPanning ? "cursor-grabbing" : ""}`}
          style={{ backgroundColor: bgHex, colorScheme: resolvedTheme }}
          data-testid="architecture-canvas"
          data-canvas-theme={theme}
          data-topology-fingerprint={topologyFingerprint ?? ""}
        onMouseDownCapture={(ev) => {
          if (ev.button === 0 && ev.ctrlKey) {
            ev.preventDefault();
            ev.stopPropagation();
          }
        }}
        onPointerDownCapture={handlePointerDownCapture}
        onPointerMoveCapture={handlePointerMoveCapture}
        onPointerUpCapture={endCtrlPan}
        onPointerCancelCapture={endCtrlPan}
      >
        <ReactFlow
          style={
            {
              colorScheme: resolvedTheme,
              backgroundColor: bgHex,
              "--xy-background-color": bgHex,
              "--xy-background-color-default": bgHex
            } as React.CSSProperties
          }
          nodes={renderedNodes}
          edges={edges}
          nodeTypes={NODE_TYPES}
          edgeTypes={EDGE_TYPES}
          onNodesChange={onNodesChange}
          onEdgesChange={onEdgesChange}
          selectionOnDrag
          selectionMode={SelectionMode.Full}
          autoPanOnNodeDrag={false}
          autoPanOnConnect={false}
          elevateNodesOnSelect={false}
          elevateEdgesOnSelect={false}
          connectionMode={ConnectionMode.Loose}
          connectionLineType={ConnectionLineType.SmoothStep}
          connectionLineStyle={{ stroke: "#FF9900", strokeWidth: 2, strokeDasharray: "5 4" }}
          onConnect={({ source, target }) => {
            if (!previewActive && source && target && source !== target) {
              setQuickConnectAnchor(null);
              onConnectNodes?.(source, target);
            }
          }}
          panOnDrag={[1]}
          panOnScroll={false}
          zoomOnScroll
          multiSelectionKeyCode={["Shift"]}
          deleteKeyCode={previewActive ? null : ["Backspace", "Delete"]}
          selectionKeyCode={null}
          onDelete={({ nodes: deletedNodes, edges: deletedEdges }) => {
            if (previewActive) return;
            const targets: DeleteElementTarget[] = [
              ...deletedNodes.map((n) => ({
                type: (n.type === "awsContainer" ? "container" : "node") as "container" | "node",
                id: n.id
              })),
              ...deletedEdges.map((e) => ({ type: "edge" as const, id: e.id }))
            ];
            if (targets.length > 0) onDeleteElements(targets);
          }}
          onNodeClick={(ev, node) => {
            if (ev.shiftKey) return;
            lastExternalSelectedRef.current = node.id;
            onSelect({ type: node.type === "awsContainer" ? "container" : "node", id: node.id });
          }}
          onEdgeClick={(_ev, edge) => {
            lastExternalSelectedRef.current = edge.id;
            onSelect({ type: "edge", id: edge.id });
          }}
          onPaneClick={() => {
            setQuickConnectAnchor(null);
            onSelect(null);
          }}
          onNodeDrag={(_ev, node) => {
            if (previewActive || node.type !== "awsService") return;
            const hit = findDropTargetContainer(toNodeBox(node), containerBoxes);
            setDropTargetId((prev) => (prev === hit ? prev : hit));
          }}
          onNodeDragStop={(_ev, node, draggedNodes) => {
            setDropTargetId(null);
            if (previewActive) return;
            if (onMoveNodeParent && node.type === "awsService" && (!draggedNodes || draggedNodes.length <= 1)) {
              const nextParent = findDropTargetContainer(toNodeBox(node), containerBoxes);
              const prevParent = (node.data as { parent?: string | null } | undefined)?.parent ?? null;
              if (nextParent !== prevParent) {
                onMoveNodeParent(node.id, nextParent, node.position);
                return;
              }
            }
            onPinElements(toPinTargets(draggedNodes && draggedNodes.length > 0 ? draggedNodes : [node]));
          }}
          onSelectionDragStop={(_ev, draggedNodes) => {
            if (previewActive) return;
            if (draggedNodes.length > 0) onPinElements(toPinTargets(draggedNodes));
          }}
          fitView
          fitViewOptions={FIT_VIEW_OPTIONS}
          minZoom={0.2}
          maxZoom={2.5}
          proOptions={{ hideAttribution: true }}
        >
          <Background variant={BackgroundVariant.Dots} bgColor={bgHex} gap={20} size={1.4} color={dotColor} />
          <Controls position="bottom-right" fitViewOptions={FIT_VIEW_OPTIONS} />
          {showMiniMap ? (
            <MiniMap position="bottom-right" style={{ marginRight: 44 }} pannable zoomable nodeColor={(n) => (n.type === "awsContainer" ? "#cbd5e1" : "#FF9900")} maskColor={isLight ? "rgba(241, 245, 249, 0.7)" : "rgba(6, 17, 36, 0.72)"} />
          ) : null}
        </ReactFlow>

        {dropTargetId && !previewActive ? (
          <div data-testid="drop-target-pill" className="p2a-btn-accent pointer-events-none absolute top-3 left-1/2 z-30 -translate-x-1/2 rounded-full border px-3 py-1 text-[11px] font-semibold shadow">
            Drop into {dropTargetId}
          </div>
        ) : null}

        {previewActive ? (
          <div role="status" data-testid="canvas-preview-banner" className="p2a-drawer pointer-events-auto absolute top-3 left-1/2 z-30 flex -translate-x-1/2 items-center gap-2 rounded-full border border-emerald-500/60 px-3 py-1.5 text-xs shadow-xl backdrop-blur-md">
            <span className="h-2 w-2 shrink-0 rounded-full bg-emerald-400" />
            <span className="whitespace-nowrap font-semibold">AI Preview Mode — Not committed yet</span>
            {previewOverlay?.summary ? <span className="hidden max-w-[180px] truncate text-[11px] opacity-75 md:inline">{previewOverlay.summary}</span> : null}
            {previewOverlay?.onApprove ? (
              <button type="button" disabled={previewOverlay.busy} onClick={previewOverlay.onApprove} className="rounded-full bg-emerald-600 px-2.5 py-0.5 text-[11px] font-semibold text-white disabled:opacity-40">
                Approve &amp; Commit
              </button>
            ) : null}
            {previewOverlay?.onDiscard ? (
              <button type="button" disabled={previewOverlay.busy} onClick={previewOverlay.onDiscard} className="p2a-card rounded-full border px-2.5 py-0.5 text-[11px] font-medium disabled:opacity-40">
                Discard
              </button>
            ) : null}
          </div>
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
      </CanvasEdgeRouteContext.Provider>
    </CanvasQuickConnectContext.Provider>
  );
};
