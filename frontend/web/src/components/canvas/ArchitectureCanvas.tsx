import React, { useCallback, useMemo } from "react";
import { ReactFlowProvider } from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  IntPoint,
  LayoutResult,
  ResolvedTheme,
  ThemePreset
} from "../../api/types";
import type { CollabRemoteCursor } from "../../collab/p2pCollab";
import type { AlignMode } from "../../canvas/patches/clipboardAlign";
import { buildServiceMetadataIndex } from "../../canvas/containerPresentation";
import type { PinElementTarget, QuickConnectDirection } from "../../canvas/patches/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/patches/topologyPatchBuilder";
import { layoutResultToReactFlow, type PreviewDiffSets } from "../../canvas/viewModel";
import type { NodeReparentMove } from "../../canvas/viewportInteraction";
import type { SelectedElement } from "../../hooks/canvas/useCanvasMutations";
import {
  CanvasInteractionContext,
  type CanvasInlineRenameState,
  type CanvasInteractionState,
  type CanvasMinistackNodeBadge,
  type CanvasPlaybackOverlayState,
  type NodeDisplayMode
} from "./nodes/CanvasNodes";
import { CanvasViewport, type CanvasPreviewOverlay } from "./CanvasViewport";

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
  busy?: boolean;
  topologyFingerprint?: string;
  nodeDisplayMode?: NodeDisplayMode;
  animateEdges?: boolean;
  playback?: CanvasPlaybackOverlayState | null;
  ministackBadges?: ReadonlyMap<string, CanvasMinistackNodeBadge> | null;
  onOpenMinistackConsole?: ((nodeId: string) => void) | null;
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

export interface CanvasCollabSlice {
  active?: boolean;
  activePageId?: string;
  remoteCursors?: readonly CollabRemoteCursor[];
  onPointerMove?: (x: number, y: number) => void;
  onPointerLeave?: () => void;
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
  collab?: CanvasCollabSlice;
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
  collab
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
    busy = false,
    topologyFingerprint,
    nodeDisplayMode = "icon",
    animateEdges = false,
    playback = null,
    ministackBadges = null,
    onOpenMinistackConsole = null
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
      nodeDisplayMode,
      animateEdges,
      playback,
      ministackBadges,
      onOpenMinistackConsole,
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
      nodeDisplayMode,
      animateEdges,
      playback,
      ministackBadges,
      onOpenMinistackConsole,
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
      topologyFingerprint: topologyFingerprint ?? layout?.topology_fingerprint
    }),
    [fitSignal, showMiniMap, topologyFingerprint, layout?.topology_fingerprint]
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
          collab={collab}
        />
      </ReactFlowProvider>
    </CanvasInteractionContext.Provider>
  );
};
