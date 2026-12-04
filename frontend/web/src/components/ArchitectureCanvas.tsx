import React, { Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  BackgroundVariant,
  ConnectionLineType,
  ConnectionMode,
  Controls,
  MiniMap,
  ReactFlow,
  ReactFlowProvider,
  SelectionMode,
  useEdgesState,
  useNodesState,
  useReactFlow,
  type Edge as RfEdge,
  type Node as RfNode
} from "@xyflow/react";
import { FileUp, Layers, Sparkles } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  LayoutResult,
  ThemePreset
} from "../api/types";
import {
  layoutResultToReactFlow,
  type DeleteElementTarget,
  type PinElementTarget,
  type PreviewDiffSets,
  type QuickConnectDirection
} from "../canvas/layoutAdapter";
import {
  AwsContainerNode,
  AwsServiceNode,
  CanvasApiContext,
  CanvasQuickConnectContext,
  CanvasResizeContext,
  CanvasThemeContext,
  OrthogonalRustEdge
} from "./CanvasNodes";
import type { QuickConnectAnchor } from "./QuickConnectPicker";

const QuickConnectPicker = React.lazy(() => import("./QuickConnectPicker"));

export interface SelectedElement {
  type: "node" | "container";
  id: string;
}

export interface CanvasPreviewOverlay {
  active: boolean;
  summary?: string;
  busy?: boolean;
  onApprove?: () => void;
  onDiscard?: () => void;
}

interface ArchitectureCanvasProps {
  api: LocalCanvasApiClient;
  document: ArchitectureDocument | null;
  layout: LayoutResult | null;
  theme: ThemePreset;
  selected: SelectedElement | null;
  bottleneckNodeIds: ReadonlySet<string>;
  iconAssetBySlug: Readonly<Record<string, string>>;
  catalogEntries?: CatalogIconEntry[];
  fitSignal: number;
  showMiniMap?: boolean;
  previewDiff?: PreviewDiffSets;
  previewOverlay?: CanvasPreviewOverlay;
  viewportCenterRef?: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElements: (items: PinElementTarget[]) => void;
  onDeleteElements: (items: DeleteElementTarget[]) => void;
  onQuickConnectService?: (
    sourceNodeId: string,
    direction: QuickConnectDirection,
    entry: CatalogIconEntry
  ) => void;
  onConnectNodes?: (sourceNodeId: string, targetNodeId: string) => void;
  onLoadSample: () => void;
  onImportFile: () => void;
  onOpenAiGenerate: () => void;
}

const NODE_TYPES = {
  awsContainer: AwsContainerNode,
  awsService: AwsServiceNode
};

const EDGE_TYPES = {
  orthogonalRust: OrthogonalRustEdge
};

// @xyflow/react v13 treats numeric padding as raw pixels (0.14 => 0px).
// Use explicit pixel padding with extra left clearance for the floating CanvasToolDock.
const FIT_VIEW_OPTIONS = {
  padding: {
    top: "48px",
    right: "56px",
    bottom: "56px",
    left: "92px"
  }
} as const;

function toPinTargets(draggedNodes: RfNode[]): PinElementTarget[] {
  return draggedNodes.map((n) => ({
    type: n.type === "awsContainer" ? "container" : "node",
    id: n.id,
    x: n.position.x,
    y: n.position.y
  }));
}

const CanvasViewportInner: React.FC<{
  api: LocalCanvasApiClient;
  catalogEntries: CatalogIconEntry[];
  rfNodes: RfNode[];
  rfEdges: RfEdge[];
  theme: ThemePreset;
  fitSignal: number;
  showMiniMap: boolean;
  selectedId: string | null;
  previewOverlay?: CanvasPreviewOverlay;
  viewportCenterRef?: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElements: (items: PinElementTarget[]) => void;
  onDeleteElements: (items: DeleteElementTarget[]) => void;
  onQuickConnectService?: (
    sourceNodeId: string,
    direction: QuickConnectDirection,
    entry: CatalogIconEntry
  ) => void;
  onConnectNodes?: (sourceNodeId: string, targetNodeId: string) => void;
}> = ({
  api,
  catalogEntries,
  rfNodes,
  rfEdges,
  theme,
  fitSignal,
  showMiniMap,
  selectedId,
  previewOverlay,
  viewportCenterRef,
  onSelect,
  onPinElements,
  onDeleteElements,
  onQuickConnectService,
  onConnectNodes
}) => {
  const [nodes, setNodes, onNodesChange] = useNodesState<RfNode>(rfNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState<RfEdge>(rfEdges);
  const [ctrlPanning, setCtrlPanning] = useState(false);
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
  const { fitView, getViewport, setViewport, screenToFlowPosition } = useReactFlow();

  useEffect(() => {
    if (!viewportCenterRef) return;
    viewportCenterRef.current = () => {
      const box = canvasWrapRef.current?.getBoundingClientRect();
      if (box && box.width > 0 && box.height > 0) {
        const pt = screenToFlowPosition({
          x: box.left + box.width / 2,
          y: box.top + box.height / 2
        });
        return { x: Math.round(pt.x), y: Math.round(pt.y) };
      }
      const vp = getViewport();
      return {
        x: Math.round((480 - vp.x) / (vp.zoom || 1)),
        y: Math.round((320 - vp.y) / (vp.zoom || 1))
      };
    };
    return () => {
      viewportCenterRef.current = null;
    };
  }, [viewportCenterRef, screenToFlowPosition, getViewport]);

  useEffect(() => {
    setNodes((prev) => {
      const prevSelected = new Set(prev.filter((n) => n.selected).map((n) => n.id));
      return rfNodes.map((n) => ({
        ...n,
        selected: prevSelected.has(n.id)
      }));
    });
    setEdges(rfEdges);
  }, [rfNodes, rfEdges, setNodes, setEdges]);

  // Sync single-element selection triggered externally (e.g., clicking Outline sidebar or adding a container).
  const lastExternalSelectedRef = useRef<string | null>(null);
  useEffect(() => {
    if (selectedId === lastExternalSelectedRef.current) return;
    lastExternalSelectedRef.current = selectedId;
    if (!selectedId) return;
    setNodes((prev) => {
      const alreadyOnlySelected =
        prev.some((n) => n.id === selectedId && n.selected) &&
        prev.filter((n) => n.selected).length === 1;
      if (alreadyOnlySelected) return prev;
      return prev.map((n) => ({ ...n, selected: n.id === selectedId }));
    });
  }, [selectedId, setNodes]);

  const lastAppliedFitSignalRef = useRef(0);
  useEffect(() => {
    if (fitSignal > 0 && fitSignal !== lastAppliedFitSignalRef.current && rfNodes.length > 0) {
      lastAppliedFitSignalRef.current = fitSignal;
      const t = setTimeout(() => {
        void fitView({ ...FIT_VIEW_OPTIONS, duration: 0 });
      }, 20);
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
      try {
        ev.currentTarget.setPointerCapture(ev.pointerId);
      } catch {
        // Ignore synthetic pointer events without active pointerId.
      }
      setCtrlPanning(true);
    }
  };

  const handlePointerMoveCapture = (ev: React.PointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag) return;
    ev.preventDefault();
    ev.stopPropagation();
    const dx = ev.clientX - drag.startClientX;
    const dy = ev.clientY - drag.startClientY;
    void setViewport(
      {
        x: drag.startVpX + dx,
        y: drag.startVpY + dy,
        zoom: drag.zoom
      },
      { duration: 0 }
    );
  };

  const endCtrlPan = (ev: React.PointerEvent<HTMLDivElement>) => {
    const drag = panDragRef.current;
    if (!drag) return;
    ev.stopPropagation();
    panDragRef.current = null;
    try {
      if (ev.currentTarget.hasPointerCapture(drag.pointerId)) {
        ev.currentTarget.releasePointerCapture(drag.pointerId);
      }
    } catch {
      // Ignore synthetic events.
    }
    setCtrlPanning(false);
  };

  const handleMouseDownCapture = (ev: React.MouseEvent<HTMLDivElement>) => {
    if (ev.button === 0 && ev.ctrlKey) {
      ev.preventDefault();
      ev.stopPropagation();
    }
  };

  const openQuickConnectPicker = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => {
      const wrap = canvasWrapRef.current;
      const box = wrap?.getBoundingClientRect();
      const x = box ? anchorRect.left + anchorRect.width / 2 - box.left : anchorRect.left;
      const y = box ? anchorRect.top + anchorRect.height / 2 - box.top : anchorRect.top;
      if (box) {
        setContainerSize({ width: box.width, height: box.height });
      }
      setQuickConnectAnchor({ sourceNodeId, direction, x, y });
    },
    []
  );

  const previewActive = Boolean(previewOverlay?.active);

  const quickConnectCtxValue = useMemo(
    () =>
      !previewActive && onQuickConnectService
        ? {
            activeNodeId: quickConnectAnchor?.sourceNodeId ?? null,
            openPicker: openQuickConnectPicker
          }
        : null,
    [previewActive, onQuickConnectService, quickConnectAnchor?.sourceNodeId, openQuickConnectPicker]
  );

  const isLight = theme === "light";
  const bgHex = theme === "light" ? "#f8fafc" : theme === "dark" ? "#061124" : "#0b1a30";
  const dotColor = isLight ? "#1e293b" : "rgba(255, 255, 255, 0.36)";

  return (
    <CanvasQuickConnectContext.Provider value={quickConnectCtxValue}>
      <div
        ref={canvasWrapRef}
        className={`relative h-full w-full ${ctrlPanning ? "cursor-grabbing" : ""}`}
        style={{ backgroundColor: bgHex, colorScheme: isLight ? "light" : "dark" }}
        data-testid="architecture-canvas"
        data-canvas-theme={theme}
        onMouseDownCapture={handleMouseDownCapture}
        onPointerDownCapture={handlePointerDownCapture}
        onPointerMoveCapture={handlePointerMoveCapture}
        onPointerUpCapture={endCtrlPan}
        onPointerCancelCapture={endCtrlPan}
      >
      <ReactFlow
        style={
          {
            colorScheme: isLight ? "light" : "dark",
            backgroundColor: bgHex,
            "--xy-background-color": bgHex,
            "--xy-background-color-default": bgHex
          } as React.CSSProperties
        }
        nodes={nodes}
        edges={edges}
        nodeTypes={NODE_TYPES}
        edgeTypes={EDGE_TYPES}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        selectionOnDrag={true}
        selectionMode={SelectionMode.Full}
        autoPanOnNodeDrag={false}
        autoPanOnConnect={false}
        elevateNodesOnSelect={false}
        elevateEdgesOnSelect={false}
        connectionMode={ConnectionMode.Loose}
        connectionLineType={ConnectionLineType.SmoothStep}
        connectionLineStyle={{
          stroke: "#FF9900",
          strokeWidth: 2,
          strokeDasharray: "5 4"
        }}
        onConnect={({ source, target }) => {
          if (!previewActive && source && target && source !== target) {
            setQuickConnectAnchor(null);
            onConnectNodes?.(source, target);
          }
        }}
        panOnDrag={[1]}
        panOnScroll={false}
        zoomOnScroll={true}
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
          if (targets.length > 0) {
            onDeleteElements(targets);
          }
        }}
        onNodeClick={(_ev, node) => {
          onSelect({
            type: node.type === "awsContainer" ? "container" : "node",
            id: node.id
          });
        }}
        onPaneClick={() => {
          setQuickConnectAnchor(null);
          onSelect(null);
        }}
        onNodeDragStop={(_ev, node, draggedNodes) => {
          if (previewActive) return;
          const batch = draggedNodes && draggedNodes.length > 0 ? draggedNodes : [node];
          onPinElements(toPinTargets(batch));
        }}
        onSelectionDragStop={(_ev, draggedNodes) => {
          if (previewActive) return;
          if (draggedNodes.length > 0) {
            onPinElements(toPinTargets(draggedNodes));
          }
        }}
        fitView
        fitViewOptions={FIT_VIEW_OPTIONS}
        minZoom={0.2}
        maxZoom={2.5}
        proOptions={{ hideAttribution: true }}
      >
        <Background
          variant={BackgroundVariant.Dots}
          bgColor={bgHex}
          gap={20}
          size={1.4}
          color={dotColor}
        />
        <Controls position="bottom-right" fitViewOptions={FIT_VIEW_OPTIONS} />
        {showMiniMap ? (
          <MiniMap
            position="bottom-right"
            style={{ marginRight: 44 }}
            pannable
            zoomable
            nodeColor={(n) => (n.type === "awsContainer" ? "#cbd5e1" : "#FF9900")}
            maskColor={isLight ? "rgba(241, 245, 249, 0.7)" : "rgba(6, 17, 36, 0.72)"}
          />
        ) : null}
      </ReactFlow>

      {previewActive ? (
        <div
          role="status"
          data-testid="canvas-preview-banner"
          className={`pointer-events-auto absolute top-3 left-1/2 z-30 flex -translate-x-1/2 items-center gap-2.5 rounded-full border px-3.5 py-1.5 text-xs shadow-xl backdrop-blur-md ${
            isLight
              ? "border-emerald-500/60 bg-white/95 text-slate-900"
              : "border-emerald-400/50 bg-[#0b1628]/95 text-slate-100"
          }`}
        >
          <span className="h-2 w-2 shrink-0 rounded-full bg-emerald-400" />
          <span className="whitespace-nowrap font-semibold">AI Preview Mode — Not committed yet</span>
          {previewOverlay?.summary ? (
            <span className="hidden max-w-[180px] truncate text-[11px] opacity-75 md:inline">
              {previewOverlay.summary}
            </span>
          ) : null}
          {previewOverlay?.onApprove ? (
            <button
              type="button"
              disabled={previewOverlay.busy}
              onClick={previewOverlay.onApprove}
              className="rounded-full bg-emerald-600 px-2.5 py-0.5 text-[11px] font-semibold text-white hover:bg-emerald-700 disabled:opacity-40"
            >
              Approve &amp; Commit
            </button>
          ) : null}
          {previewOverlay?.onDiscard ? (
            <button
              type="button"
              disabled={previewOverlay.busy}
              onClick={previewOverlay.onDiscard}
              className={`rounded-full border px-2.5 py-0.5 text-[11px] font-medium disabled:opacity-40 ${
                isLight
                  ? "border-slate-300 bg-white text-slate-700 hover:bg-slate-100"
                  : "border-slate-600 bg-slate-800/80 text-slate-200 hover:bg-slate-700"
              }`}
            >
              Discard
            </button>
          ) : null}
        </div>
      ) : null}

      {!previewActive && quickConnectAnchor && onQuickConnectService ? (
        <Suspense fallback={null}>
          <QuickConnectPicker
            api={api}
            catalogEntries={catalogEntries}
            theme={theme}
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
    </CanvasQuickConnectContext.Provider>
  );
};

export const ArchitectureCanvas: React.FC<ArchitectureCanvasProps> = ({
  api,
  document,
  layout,
  theme,
  selected,
  bottleneckNodeIds,
  iconAssetBySlug,
  catalogEntries = [],
  fitSignal,
  showMiniMap = false,
  previewDiff,
  previewOverlay,
  viewportCenterRef,
  onSelect,
  onPinElements,
  onDeleteElements,
  onQuickConnectService,
  onConnectNodes,
  onLoadSample,
  onImportFile,
  onOpenAiGenerate
}) => {
  const previewActive = Boolean(previewOverlay?.active);
  const { nodes: rfNodes, edges: rfEdges } = useMemo(
    () =>
      layoutResultToReactFlow(document, layout, {
        bottleneckNodeIds,
        iconAssetBySlug,
        previewDiff
      }),
    [document, layout, bottleneckNodeIds, iconAssetBySlug, previewDiff]
  );

  if (!document || !layout) {
    return (
      <div
        data-testid="welcome-empty-state"
        className="flex h-full w-full flex-col items-center justify-center bg-gradient-to-br from-slate-50 via-white to-amber-50/40 p-8"
      >
        <div className="max-w-2xl text-center">
          <div className="mx-auto mb-4 inline-flex h-12 w-12 items-center justify-center rounded-xl bg-[#232F3E] text-[#FF9900] shadow-md">
            <Layers className="h-6 w-6" />
          </div>
          <h2 className="text-2xl font-bold tracking-tight text-slate-900">
            prompt2aws Local Architecture Workbench
          </h2>
          <p className="mt-2 text-sm text-slate-600">
            Local-first AWS diagramming, Rust deterministic auto-layout, Terraform HCL baseline,
            offline cost estimation, and bounded simulation — zero cloud credentials required to start.
          </p>

          <div className="mt-8 grid grid-cols-1 gap-4 sm:grid-cols-3">
            <button
              type="button"
              onClick={onLoadSample}
              className="group flex flex-col items-center rounded-xl border border-slate-200 bg-white p-5 text-center shadow-xs transition hover:border-[#FF9900] hover:shadow-md"
            >
              <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-amber-100 text-amber-700 group-hover:bg-[#FF9900] group-hover:text-white">
                <Layers className="h-5 w-5" />
              </span>
              <span className="text-sm font-semibold text-slate-900">Load AWS Sample</span>
              <span className="mt-1 text-xs text-slate-500">
                Open VPC + ALB + ECS + RDS golden fixture
              </span>
            </button>

            <button
              type="button"
              onClick={onImportFile}
              className="group flex flex-col items-center rounded-xl border border-slate-200 bg-white p-5 text-center shadow-xs transition hover:border-emerald-500 hover:shadow-md"
            >
              <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-emerald-100 text-emerald-700 group-hover:bg-emerald-600 group-hover:text-white">
                <FileUp className="h-5 w-5" />
              </span>
              <span className="text-sm font-semibold text-slate-900">Import .p2a.yaml / .drawio</span>
              <span className="mt-1 text-xs text-slate-500">
                Validate and import local architecture files
              </span>
            </button>

            <button
              type="button"
              onClick={onOpenAiGenerate}
              className="group flex flex-col items-center rounded-xl border border-slate-200 bg-white p-5 text-center shadow-xs transition hover:border-indigo-500 hover:shadow-md"
            >
              <span className="mb-3 inline-flex h-10 w-10 items-center justify-center rounded-lg bg-indigo-100 text-indigo-700 group-hover:bg-indigo-600 group-hover:text-white">
                <Sparkles className="h-5 w-5" />
              </span>
              <span className="text-sm font-semibold text-slate-900">Generate with AI</span>
              <span className="mt-1 text-xs text-slate-500">
                Describe AWS workload — preview & approve diff
              </span>
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <CanvasApiContext.Provider value={api}>
      <CanvasThemeContext.Provider value={theme}>
        <CanvasResizeContext.Provider
          value={
            previewActive
              ? null
              : (id, x, y, w, h) => onPinElements([{ type: "container", id, x, y, w, h }])
          }
        >
          <ReactFlowProvider>
            <CanvasViewportInner
              api={api}
              catalogEntries={catalogEntries}
              rfNodes={rfNodes}
              rfEdges={rfEdges}
              theme={theme}
              fitSignal={fitSignal}
              showMiniMap={showMiniMap}
              selectedId={selected?.id ?? null}
              previewOverlay={previewOverlay}
              viewportCenterRef={viewportCenterRef}
              onSelect={onSelect}
              onPinElements={onPinElements}
              onDeleteElements={onDeleteElements}
              onQuickConnectService={onQuickConnectService}
              onConnectNodes={onConnectNodes}
            />
          </ReactFlowProvider>
        </CanvasResizeContext.Provider>
      </CanvasThemeContext.Provider>
    </CanvasApiContext.Provider>
  );
};
