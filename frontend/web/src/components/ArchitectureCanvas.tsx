import React, { useEffect, useMemo } from "react";
import {
  Background,
  BackgroundVariant,
  Controls,
  MiniMap,
  ReactFlow,
  ReactFlowProvider,
  useEdgesState,
  useNodesState,
  useReactFlow,
  type Edge as RfEdge,
  type Node as RfNode
} from "@xyflow/react";
import { FileUp, Layers, Sparkles } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, LayoutResult, ThemePreset } from "../api/types";
import { layoutResultToReactFlow } from "../canvas/layoutAdapter";
import {
  AwsContainerNode,
  AwsServiceNode,
  CanvasApiContext,
  OrthogonalRustEdge
} from "./CanvasNodes";

export interface SelectedElement {
  type: "node" | "container";
  id: string;
}

interface ArchitectureCanvasProps {
  api: LocalCanvasApiClient;
  document: ArchitectureDocument | null;
  layout: LayoutResult | null;
  theme: ThemePreset;
  selected: SelectedElement | null;
  bottleneckNodeIds: ReadonlySet<string>;
  iconAssetBySlug: Readonly<Record<string, string>>;
  fitSignal: number;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElement: (type: "node" | "container", id: string, x: number, y: number) => void;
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

const CanvasViewportInner: React.FC<{
  rfNodes: RfNode[];
  rfEdges: RfEdge[];
  theme: ThemePreset;
  fitSignal: number;
  onSelect: (sel: SelectedElement | null) => void;
  onPinElement: (type: "node" | "container", id: string, x: number, y: number) => void;
}> = ({ rfNodes, rfEdges, theme, fitSignal, onSelect, onPinElement }) => {
  const [nodes, setNodes, onNodesChange] = useNodesState<RfNode>(rfNodes);
  const [edges, setEdges, onEdgesChange] = useEdgesState<RfEdge>(rfEdges);
  const { fitView } = useReactFlow();

  useEffect(() => {
    setNodes(rfNodes);
    setEdges(rfEdges);
  }, [rfNodes, rfEdges, setNodes, setEdges]);

  useEffect(() => {
    if (fitSignal > 0 && rfNodes.length > 0) {
      const t = setTimeout(() => {
        void fitView({ padding: 0.14, duration: 220 });
      }, 30);
      return () => clearTimeout(t);
    }
    return undefined;
  }, [fitSignal, rfNodes.length, fitView]);

  const bgClass =
    theme === "dark"
      ? "bg-slate-900"
      : theme === "minimal_bw"
        ? "bg-white"
        : "bg-slate-50";

  return (
    <div className={`h-full w-full ${bgClass}`} data-testid="architecture-canvas">
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={NODE_TYPES}
        edgeTypes={EDGE_TYPES}
        onNodesChange={onNodesChange}
        onEdgesChange={onEdgesChange}
        onNodeClick={(_ev, node) => {
          onSelect({
            type: node.type === "awsContainer" ? "container" : "node",
            id: node.id
          });
        }}
        onPaneClick={() => onSelect(null)}
        onNodeDragStop={(_ev, node) => {
          onPinElement(
            node.type === "awsContainer" ? "container" : "node",
            node.id,
            node.position.x,
            node.position.y
          );
        }}
        fitView
        fitViewOptions={{ padding: 0.14 }}
        minZoom={0.2}
        maxZoom={2.5}
        proOptions={{ hideAttribution: true }}
      >
        <Background
          variant={BackgroundVariant.Dots}
          gap={20}
          size={1.2}
          color={theme === "dark" ? "#334155" : "#cbd5e1"}
        />
        <Controls position="bottom-left" />
        <MiniMap
          position="bottom-right"
          pannable
          zoomable
          nodeColor={(n) => (n.type === "awsContainer" ? "#cbd5e1" : "#FF9900")}
          maskColor={theme === "dark" ? "rgba(15, 23, 42, 0.7)" : "rgba(241, 245, 249, 0.7)"}
        />
      </ReactFlow>
    </div>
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
  fitSignal,
  onSelect,
  onPinElement,
  onLoadSample,
  onImportFile,
  onOpenAiGenerate
}) => {
  const { nodes: rfNodes, edges: rfEdges } = useMemo(() => {
    const converted = layoutResultToReactFlow(document, layout, {
      bottleneckNodeIds,
      iconAssetBySlug
    });
    if (!selected) return converted;
    return {
      nodes: converted.nodes.map((n) => ({
        ...n,
        selected: n.id === selected.id
      })),
      edges: converted.edges
    };
  }, [document, layout, bottleneckNodeIds, iconAssetBySlug, selected]);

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
      <ReactFlowProvider>
        <CanvasViewportInner
          rfNodes={rfNodes}
          rfEdges={rfEdges}
          theme={theme}
          fitSignal={fitSignal}
          onSelect={onSelect}
          onPinElement={onPinElement}
        />
      </ReactFlowProvider>
    </CanvasApiContext.Provider>
  );
};
