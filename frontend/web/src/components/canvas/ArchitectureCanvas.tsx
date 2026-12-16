import React, { Suspense, lazy, useCallback, useMemo } from "react";
import { ReactFlowProvider } from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  DocumentSummary,
  IntPoint,
  LayoutResult,
  ResolvedTheme,
  SampleId,
  ThemePreset
} from "../../api/types";
import type { AlignMode } from "../../canvas/clipboardAlign";
import { buildServiceMetadataIndex } from "../../canvas/containerPresentation";
import type { PinElementTarget, QuickConnectDirection } from "../../canvas/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/topologyPatchBuilder";
import { layoutResultToReactFlow, type PreviewDiffSets } from "../../canvas/viewModel";
import type { NodeReparentMove } from "../../canvas/viewportInteraction";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import {
  CanvasInteractionContext,
  type CanvasInlineRenameState,
  type CanvasInteractionState
} from "./CanvasNodes";
import { CanvasViewport, type CanvasPreviewOverlay } from "./CanvasViewport";

const WelcomeEmptyState = lazy(() =>
  import("./WelcomeEmptyState").then((m) => ({ default: m.WelcomeEmptyState }))
);

export type { CanvasPreviewOverlay, SelectedElement };

export interface CanvasCatalogSlice {
  iconAssetBySlug: Readonly<Record<string, string>>;
  entries?: CatalogIconEntry[];
  metadata?: CatalogMetadataResponse | null;
  mode?: string;
}

export interface CanvasDisplaySlice {
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
  fitSignal: number;
  showMiniMap?: boolean;
  snapToGrid?: boolean;
  busy?: boolean;
  topologyFingerprint?: string;
}

export interface CanvasSelectionSlice {
  selected: SelectedElement | null;
  bottleneckNodeIds: ReadonlySet<string>;
  onSelect: (sel: SelectedElement | null) => void;
  onClearBottlenecks?: () => void;
}

export interface CanvasPreviewSlice {
  diff?: PreviewDiffSets;
  overlay?: CanvasPreviewOverlay;
}

export interface CanvasViewportRefs {
  centerRef?: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  focusRef?: React.MutableRefObject<((x: number, y: number) => void) | null>;
}

export interface CanvasMutationHandlers {
  onPinElements: (items: PinElementTarget[]) => void;
  onMoveNodeParent?: (nodeId: string, newParentId: string | null, pinPosition?: { x: number; y: number }) => void;
  onReparentNodes?: (moves: NodeReparentMove[]) => void;
  onDropCatalogEntry?: (entry: CatalogIconEntry, parentId: string | null, position: { x: number; y: number }) => void;
  onDropFile?: (file: File) => void;
  onDeleteElements: (items: DeleteElementTarget[]) => void;
  onSetEdgeWaypoints?: (edgeId: string, waypoints: IntPoint[]) => void;
  onAlignSelected?: (selectedIds: string[], mode: AlignMode) => void;
  onCopySelected?: (selectedIds: string[]) => void;
  onPasteClipboard?: () => void;
  onDuplicateSelected?: (selectedIds: string[]) => void;
  onQuickConnectService?: (sourceNodeId: string, direction: QuickConnectDirection, entry: CatalogIconEntry) => void;
  onConnectNodes?: (sourceNodeId: string, targetNodeId: string) => void;
  onRenameNode?: (nodeId: string, label: string) => void;
  onRenameContainer?: (containerId: string, label: string) => void;
  onRenameEdge?: (edgeId: string, label: string) => void;
  onUpdateAnnotationText?: (annotationId: string, text: string) => void;
}

export interface CanvasEmptyStateActions {
  recentDocuments?: DocumentSummary[];
  onSelectDocument?: (docId: string) => void;
  onLoadSample: (sampleId?: SampleId) => void;
  onImportFile: () => void;
  onOpenAiGenerate: () => void;
}

export interface ArchitectureCanvasProps {
  api: CatalogApiPort;
  document: ArchitectureDocument | null;
  layout: LayoutResult | null;
  catalog: CanvasCatalogSlice;
  display: CanvasDisplaySlice;
  selection: CanvasSelectionSlice;
  preview?: CanvasPreviewSlice;
  viewportRefs?: CanvasViewportRefs;
  mutations: CanvasMutationHandlers;
  emptyState: CanvasEmptyStateActions;
}

export const ArchitectureCanvas: React.FC<ArchitectureCanvasProps> = ({
  api,
  document,
  layout,
  catalog,
  display,
  selection,
  preview,
  viewportRefs,
  mutations,
  emptyState
}) => {
  const {
    iconAssetBySlug,
    entries: catalogEntries = [],
    metadata: catalogMetadata = null,
    mode: catalogMode = "metadata-only"
  } = catalog;
  const {
    theme,
    resolvedTheme,
    fitSignal,
    showMiniMap = false,
    snapToGrid = false,
    busy = false,
    topologyFingerprint
  } = display;
  const { selected, bottleneckNodeIds, onSelect, onClearBottlenecks } = selection;
  const previewDiff = preview?.diff;
  const previewOverlay = preview?.overlay;
  const previewActive = Boolean(previewOverlay?.active);

  const { nodes: rfNodes, edges: rfEdges } = useMemo(
    () =>
      layoutResultToReactFlow(document, layout, {
        bottleneckNodeIds,
        iconAssetBySlug,
        builtinContainers: catalogMetadata?.builtin_containers,
        previewDiff
      }),
    [document, layout, bottleneckNodeIds, iconAssetBySlug, catalogMetadata, previewDiff]
  );

  const handleResizeContainer = useCallback(
    (id: string, x: number, y: number, w: number, h: number) => {
      mutations.onPinElements([{ type: "container", id, x, y, w, h }]);
    },
    [mutations.onPinElements]
  );
  const handleResizeAnnotation = useCallback(
    (id: string, x: number, y: number, w: number, h: number) => {
      mutations.onPinElements([{ type: "annotation", id, x, y, w, h }]);
    },
    [mutations.onPinElements]
  );

  const serviceMetadataIndex = useMemo(
    () => buildServiceMetadataIndex(catalogMetadata),
    [catalogMetadata]
  );

  const inlineRenameCtxValue = useMemo<CanvasInlineRenameState | null>(() => {
    if (
      !mutations.onRenameNode &&
      !mutations.onRenameContainer &&
      !mutations.onRenameEdge &&
      !mutations.onUpdateAnnotationText
    ) {
      return null;
    }
    return {
      busy,
      disabled: previewActive || busy,
      onRenameNode: mutations.onRenameNode ?? (() => undefined),
      onRenameContainer: mutations.onRenameContainer ?? (() => undefined),
      onRenameEdge: mutations.onRenameEdge ?? (() => undefined),
      onUpdateAnnotationText: mutations.onUpdateAnnotationText
    };
  }, [
    busy,
    previewActive,
    mutations.onRenameNode,
    mutations.onRenameContainer,
    mutations.onRenameEdge,
    mutations.onUpdateAnnotationText
  ]);

  const interactionCtxValue = useMemo<CanvasInteractionState>(
    () => ({
      iconLoader: catalogMode === "with-assets" ? api : null,
      theme,
      resolvedTheme,
      serviceMetadataIndex,
      onResizeContainer: previewActive ? null : handleResizeContainer,
      onResizeAnnotation: previewActive ? null : handleResizeAnnotation,
      inlineRename: inlineRenameCtxValue,
      onSetEdgeWaypoints: !previewActive && mutations.onSetEdgeWaypoints ? mutations.onSetEdgeWaypoints : null,
      openQuickConnectPicker: null
    }),
    [
      catalogMode,
      api,
      theme,
      resolvedTheme,
      serviceMetadataIndex,
      previewActive,
      handleResizeContainer,
      handleResizeAnnotation,
      inlineRenameCtxValue,
      mutations.onSetEdgeWaypoints
    ]
  );

  const viewportCatalog = useMemo(
    () => ({ entries: catalogEntries, metadata: catalogMetadata, mode: catalogMode }),
    [catalogEntries, catalogMetadata, catalogMode]
  );
  const viewportDisplay = useMemo(
    () => ({
      fitSignal,
      showMiniMap,
      snapToGrid,
      topologyFingerprint: topologyFingerprint ?? layout?.topology_fingerprint
    }),
    [fitSignal, showMiniMap, snapToGrid, topologyFingerprint, layout?.topology_fingerprint]
  );
  const viewportSelection = useMemo(
    () => ({
      selectedId: selected?.id ?? null,
      bottleneckCount: bottleneckNodeIds.size,
      onSelect,
      onClearBottlenecks
    }),
    [selected?.id, bottleneckNodeIds.size, onSelect, onClearBottlenecks]
  );

  if (!document || !layout) {
    return (
      <Suspense fallback={null}>
        <WelcomeEmptyState
          recentDocuments={emptyState.recentDocuments}
          onSelectDocument={emptyState.onSelectDocument}
          onLoadSample={emptyState.onLoadSample}
          onImportFile={emptyState.onImportFile}
          onDropFile={mutations.onDropFile}
          onOpenAiGenerate={emptyState.onOpenAiGenerate}
        />
      </Suspense>
    );
  }

  return (
    <CanvasInteractionContext.Provider value={interactionCtxValue}>
      <ReactFlowProvider>
        <CanvasViewport
          api={api}
          rfNodes={rfNodes}
          rfEdges={rfEdges}
          catalog={viewportCatalog}
          display={viewportDisplay}
          selection={viewportSelection}
          previewOverlay={previewOverlay}
          viewportRefs={viewportRefs}
          mutations={mutations}
        />
      </ReactFlowProvider>
    </CanvasInteractionContext.Provider>
  );
};
