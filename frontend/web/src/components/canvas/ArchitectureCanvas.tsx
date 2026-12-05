import React, { useCallback, useMemo } from "react";
import { ReactFlowProvider } from "@xyflow/react";

import type { CatalogApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  LayoutResult,
  ResolvedTheme,
  ThemePreset
} from "../../api/types";
import {
  buildServiceMetadataIndex,
  layoutResultToReactFlow,
  type DeleteElementTarget,
  type PinElementTarget,
  type PreviewDiffSets,
  type QuickConnectDirection
} from "../../canvas/layoutAdapter";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import {
  CanvasIconContext,
  CanvasResizeContext,
  CanvasServiceMetadataContext,
  CanvasThemeContext
} from "./CanvasNodes";
import { CanvasViewport, type CanvasPreviewOverlay } from "./CanvasViewport";
import { WelcomeEmptyState } from "./WelcomeEmptyState";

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

  if (!document || !layout) {
    return (
      <WelcomeEmptyState
        onLoadSample={onLoadSample}
        onImportFile={onImportFile}
        onOpenAiGenerate={onOpenAiGenerate}
      />
    );
  }

  return (
    <CanvasIconContext.Provider value={api}>
      <CanvasThemeContext.Provider value={themeCtxValue}>
        <CanvasServiceMetadataContext.Provider value={serviceMetadataIndex}>
          <CanvasResizeContext.Provider value={resizeCtxValue}>
            <ReactFlowProvider>
              <CanvasViewport
                api={api}
                catalogEntries={catalogEntries}
                catalogMetadata={catalogMetadata}
                rfNodes={rfNodes}
                rfEdges={rfEdges}
                theme={theme}
                resolvedTheme={resolvedTheme}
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
        </CanvasServiceMetadataContext.Provider>
      </CanvasThemeContext.Provider>
    </CanvasIconContext.Provider>
  );
};
