import React, { Suspense, lazy, useCallback, useMemo } from "react";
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
import { buildServiceMetadataIndex } from "../../canvas/containerPresentation";
import type { QuickConnectDirection } from "../../canvas/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/topologyPatchBuilder";
import type { AlignMode } from "../../canvas/clipboardAlign";
import { layoutResultToReactFlow, type PreviewDiffSets } from "../../canvas/viewModel";
import type { PinElementTarget } from "../../canvas/pinPatchBuilder";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import {
  CanvasIconContext,
  CanvasInlineRenameContext,
  CanvasResizeContext,
  CanvasServiceMetadataContext,
  CanvasThemeContext,
  type CanvasInlineRenameState
} from "./CanvasNodes";
import { CanvasViewport, type CanvasPreviewOverlay } from "./CanvasViewport";

const WelcomeEmptyState = lazy(() =>
  import("./WelcomeEmptyState").then((m) => ({ default: m.WelcomeEmptyState }))
);

export type { CanvasPreviewOverlay, SelectedElement };

export interface ArchitectureCanvasProps {
  api: CatalogApiPort;
  document: ArchitectureDocument | null;
  layout: LayoutResult | null;
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
  selected: SelectedElement | null;
  bottleneckNodeIds: ReadonlySet<string>;
  iconAssetBySlug: Readonly<Record<string, string>>;
  catalogEntries?: CatalogIconEntry[];
  catalogMetadata?: CatalogMetadataResponse | null;
  catalogMode?: string;
  fitSignal: number;
  showMiniMap?: boolean;
  snapToGrid?: boolean;
  busy?: boolean;
  topologyFingerprint?: string;
  previewDiff?: PreviewDiffSets;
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
  onRenameNode?: (nodeId: string, label: string) => void;
  onRenameContainer?: (containerId: string, label: string) => void;
  onRenameEdge?: (edgeId: string, label: string) => void;
  onUpdateAnnotationText?: (annotationId: string, text: string) => void;
  onLoadSample: () => void;
  onImportFile: () => void;
  onOpenAiGenerate: () => void;
}

export const ArchitectureCanvas: React.FC<ArchitectureCanvasProps> = ({
  api,
  document,
  layout,
  theme,
  resolvedTheme,
  selected,
  bottleneckNodeIds,
  iconAssetBySlug,
  catalogEntries = [],
  catalogMetadata = null,
  catalogMode = "metadata-only",
  fitSignal,
  showMiniMap = false,
  snapToGrid = false,
  busy = false,
  topologyFingerprint,
  previewDiff,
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
  onConnectNodes,
  onRenameNode,
  onRenameContainer,
  onRenameEdge,
  onUpdateAnnotationText,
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
        builtinContainers: catalogMetadata?.builtin_containers,
        previewDiff
      }),
    [document, layout, bottleneckNodeIds, iconAssetBySlug, catalogMetadata, previewDiff]
  );

  const themeCtxValue = useMemo(() => ({ theme, resolvedTheme }), [theme, resolvedTheme]);

  // Memoize resize context provider value to prevent unnecessary child re-renders (`P2-3`).
  const handleResizeContainer = useCallback(
    (id: string, x: number, y: number, w: number, h: number) => {
      onPinElements([{ type: "container", id, x, y, w, h }]);
    },
    [onPinElements]
  );

  const resizeCtxValue = useMemo(
    () => (previewActive ? null : handleResizeContainer),
    [previewActive, handleResizeContainer]
  );

  const serviceMetadataIndex = useMemo(
    () => buildServiceMetadataIndex(catalogMetadata),
    [catalogMetadata]
  );

  const inlineRenameCtxValue = useMemo<CanvasInlineRenameState | null>(() => {
    if (!onRenameNode && !onRenameContainer && !onRenameEdge && !onUpdateAnnotationText) return null;
    return {
      busy,
      disabled: previewActive || busy,
      onRenameNode: onRenameNode ?? (() => undefined),
      onRenameContainer: onRenameContainer ?? (() => undefined),
      onRenameEdge: onRenameEdge ?? (() => undefined),
      onUpdateAnnotationText
    };
  }, [busy, previewActive, onRenameNode, onRenameContainer, onRenameEdge, onUpdateAnnotationText]);

  if (!document || !layout) {
    return (
      <Suspense fallback={null}>
        <WelcomeEmptyState
          onLoadSample={onLoadSample}
          onImportFile={onImportFile}
          onOpenAiGenerate={onOpenAiGenerate}
        />
      </Suspense>
    );
  }

  return (
    <CanvasIconContext.Provider value={catalogMode === "with-assets" ? api : null}>
      <CanvasThemeContext.Provider value={themeCtxValue}>
        <CanvasServiceMetadataContext.Provider value={serviceMetadataIndex}>
          <CanvasResizeContext.Provider value={resizeCtxValue}>
            <CanvasInlineRenameContext.Provider value={inlineRenameCtxValue}>
              <ReactFlowProvider>
                <CanvasViewport
                  api={api}
                  catalogEntries={catalogEntries}
                  catalogMetadata={catalogMetadata}
                  catalogMode={catalogMode}
                  rfNodes={rfNodes}
                  rfEdges={rfEdges}
                  theme={theme}
                  resolvedTheme={resolvedTheme}
                  fitSignal={fitSignal}
                  showMiniMap={showMiniMap}
                  snapToGrid={snapToGrid}
                  selectedId={selected?.id ?? null}
                topologyFingerprint={topologyFingerprint ?? layout.topology_fingerprint}
                previewOverlay={previewOverlay}
                viewportCenterRef={viewportCenterRef}
                viewportFocusRef={viewportFocusRef}
                onSelect={onSelect}
                onPinElements={onPinElements}
                onMoveNodeParent={onMoveNodeParent}
                onDeleteElements={onDeleteElements}
                onSetEdgeWaypoints={onSetEdgeWaypoints}
                onAlignSelected={onAlignSelected}
                onCopySelected={onCopySelected}
                onPasteClipboard={onPasteClipboard}
                onDuplicateSelected={onDuplicateSelected}
                onQuickConnectService={onQuickConnectService}
                onConnectNodes={onConnectNodes}
              />
              </ReactFlowProvider>
            </CanvasInlineRenameContext.Provider>
          </CanvasResizeContext.Provider>
        </CanvasServiceMetadataContext.Provider>
      </CanvasThemeContext.Provider>
    </CanvasIconContext.Provider>
  );
};
