import React, { Suspense, lazy } from "react";

import type { CatalogApiPort } from "../api/client";
import type { ResolvedTheme } from "../api/types";
import type { useAiArchitect } from "../hooks/useAiArchitect";
import type { useCanvasMutations } from "../hooks/useCanvasMutations";
import type { useSessionModels } from "../hooks/useSessionModels";
import type { useWorkspaceDocs } from "../hooks/useWorkspaceDocs";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import type { LeftDockPanel } from "./canvas/CanvasToolDock";

const CatalogSidebar = lazy(() =>
  import("./CatalogSidebar").then((m) => ({ default: m.CatalogSidebar }))
);
const AiAssistantDrawer = lazy(() =>
  import("./ai/AiAssistantDrawer").then((m) => ({ default: m.AiAssistantDrawer }))
);

interface LeftPanelDrawerProps {
  api: CatalogApiPort;
  leftPanel: Exclude<LeftDockPanel, null>;
  resolvedTheme: ResolvedTheme;
  selected: SelectedElement | null;
  ws: ReturnType<typeof useWorkspaceDocs>;
  ai: ReturnType<typeof useAiArchitect>;
  models: ReturnType<typeof useSessionModels>;
  mutations: ReturnType<typeof useCanvasMutations>;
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
  ws,
  ai,
  models,
  mutations,
  onSelect,
  onFocusPoint,
  onTabChange,
  onClose
}) => (
  <aside
    aria-label={leftPanel === "ai" ? "AI Architect Drawer" : "AWS Catalog and Outline Drawer"}
    className={`p2a-drawer p2a-sh pointer-events-auto absolute top-3 bottom-3 left-16 z-30 flex flex-col overflow-hidden rounded-lg border ${
      leftPanel === "ai" ? "w-[356px]" : "w-72"
    }`}
  >
    <Suspense fallback={null}>
      {leftPanel === "ai" ? (
        <AiAssistantDrawer
          hasActiveDoc={Boolean(ws.activeDocId)}
          mode={ai.aiMode}
          sessionModels={models.sessionModels}
          selectedModelKey={models.selectedModelKey}
          hiddenBuiltins={models.hiddenBuiltins}
          proposal={ai.proposal}
          visualPreviewActive={ai.visualPreviewActive}
          activePreviewPageId={ai.activePreviewPageId}
          selected={selected}
          progressEvents={ai.aiProgressEvents}
          chatHistory={ai.chatHistory}
          busy={ai.aiBusy || ws.busy}
          onModeChange={ai.setAiMode}
          onSelectModelKey={models.setSelectedModelKey}
          onHiddenBuiltinsChange={models.setHiddenBuiltins}
          onSaveModel={models.handleSaveSessionModel}
          onDeleteModel={models.handleDeleteSessionModel}
          onTestModel={models.handleTestSessionModel}
          onSelectPreviewPage={ai.setActivePreviewPageId}
          onToggleVisualPreview={ai.setVisualPreviewActive}
          onRunProposal={(opts) => ai.handleRunAiProposal(opts)}
          onDistillSpec={ai.handleDistillSpec}
          onCancelRequest={ai.cancelActiveRequest}
          onAppendChatEntry={ai.appendChatEntry}
          onClearHistory={() => void ai.clearHistory()}
          onApproveCommit={() => void ai.handleApproveCommit()}
          onDiscardProposal={ai.clearProposal}
          onClose={onClose}
          prefillPrompt={ai.prefillPrompt}
          onPrefillConsumed={ai.clearPrefillPrompt}
        />
      ) : (
        <CatalogSidebar
          api={api}
          document={ws.activeDoc}
          layout={ws.layout}
          activePageId={ws.activePageId}
          selected={selected}
          busy={ws.busy}
          resolvedTheme={resolvedTheme}
          catalogEntries={ws.catalogEntries}
          catalogMetadata={ws.catalogMetadata}
          catalogMode={ws.catalogMode}
          catalogRevision={ws.catalogRevision}
          activeTab={leftPanel}
          onTabChange={onTabChange}
          onClose={onClose}
          onAddCatalogService={mutations.handleAddCatalogService}
          onSelect={onSelect}
          onFocusPoint={onFocusPoint}
          onSyncCatalog={ws.handleSyncCatalog}
        />
      )}
    </Suspense>
  </aside>
);
