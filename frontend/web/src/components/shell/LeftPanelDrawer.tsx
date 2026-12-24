import React, { Suspense, lazy } from "react";

import type { CatalogApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  LayoutResult,
  ResolvedTheme
} from "../../api/types";
import type {
  AiDrawerChatState,
  AiDrawerModelConfig,
  AiDrawerModeState,
  AiDrawerPrefillState,
  AiDrawerProposalState
} from "../ai/AiAssistantDrawer";
import type { SelectedElement } from "../canvas/ArchitectureCanvas";
import type { LeftDockPanel } from "../canvas/controls/CanvasToolDock";

const CatalogSidebar = lazy(() =>
  import("./CatalogSidebar").then((m) => ({ default: m.CatalogSidebar }))
);
const AiAssistantDrawer = lazy(() =>
  import("../ai/AiAssistantDrawer").then((m) => ({ default: m.AiAssistantDrawer }))
);

export interface LeftPanelDocSlice {
  activeDocId: string;
  activeDoc: ArchitectureDocument | null;
  layout: LayoutResult | null;
  activePageId: string;
  busy: boolean;
}

export interface LeftPanelCatalogSlice {
  catalogEntries: CatalogIconEntry[];
  catalogMetadata: CatalogMetadataResponse | null;
  catalogMode: string;
  catalogRevision: number;
  onSyncCatalog: () => Promise<void>;
}

export interface LeftPanelAiSlice {
  busy: boolean;
  modeState: AiDrawerModeState;
  modelConfig: AiDrawerModelConfig;
  proposalState: AiDrawerProposalState;
  chatState: AiDrawerChatState;
  prefill?: AiDrawerPrefillState;
}

export interface LeftPanelDrawerProps {
  api: CatalogApiPort;
  leftPanel: Exclude<LeftDockPanel, null>;
  resolvedTheme: ResolvedTheme;
  selected: SelectedElement | null;
  doc: LeftPanelDocSlice;
  catalog: LeftPanelCatalogSlice;
  aiSlice: LeftPanelAiSlice;
  onAddCatalogService: (entry: CatalogIconEntry) => void;
  onSelect: (sel: SelectedElement) => void;
  onFocusPoint?: (x: number, y: number) => void;
  onTabChange: (panel: "catalog" | "outline") => void;
  onClose: () => void;
}

export const LeftPanelDrawer: React.FC<LeftPanelDrawerProps> = ({
  api,
  leftPanel,
  resolvedTheme,
  selected,
  doc,
  catalog,
  aiSlice,
  onAddCatalogService,
  onSelect,
  onFocusPoint,
  onTabChange,
  onClose
}) => (
  <aside
    aria-label={leftPanel === "ai" ? "AI Architect Drawer" : "AWS Catalog and Outline Drawer"}
    className={`p2a-drawer p2a-sh pointer-events-auto absolute top-3 bottom-3 left-16 z-30 flex flex-col overflow-hidden rounded-lg border ${
      leftPanel === "ai" ? "w-[460px] max-w-[calc(100vw-80px)]" : "w-72"
    }`}
  >
    <Suspense fallback={null}>
      {leftPanel === "ai" ? (
        <AiAssistantDrawer
          docContext={{ hasActiveDoc: Boolean(doc.activeDocId), selected, busy: aiSlice.busy || doc.busy }}
          modeState={aiSlice.modeState}
          modelConfig={aiSlice.modelConfig}
          proposalState={aiSlice.proposalState}
          chatState={aiSlice.chatState}
          prefill={aiSlice.prefill}
          onClose={onClose}
        />
      ) : (
        <CatalogSidebar
          api={api}
          document={doc.activeDoc}
          layout={doc.layout}
          activePageId={doc.activePageId}
          selected={selected}
          busy={doc.busy}
          resolvedTheme={resolvedTheme}
          catalogEntries={catalog.catalogEntries}
          catalogMetadata={catalog.catalogMetadata}
          catalogMode={catalog.catalogMode}
          catalogRevision={catalog.catalogRevision}
          activeTab={leftPanel}
          onTabChange={onTabChange}
          onClose={onClose}
          onAddCatalogService={onAddCatalogService}
          onSelect={onSelect}
          onFocusPoint={onFocusPoint}
          onSyncCatalog={catalog.onSyncCatalog}
        />
      )}
    </Suspense>
  </aside>
);
