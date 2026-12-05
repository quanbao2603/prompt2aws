import React, { Suspense, lazy, useMemo, useRef } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import { ArchitectureCanvas } from "./components/canvas/ArchitectureCanvas";
import { CanvasToolDock } from "./components/canvas/CanvasToolDock";
import { LeftPanelDrawer } from "./components/LeftPanelDrawer";
import { TopToolbar } from "./components/toolbar/TopToolbar";
import { WorkbenchRouter } from "./components/WorkbenchRouter";
import { WorkspaceBanners } from "./components/WorkspaceBanners";
import { useWorkbenchState } from "./hooks/useWorkbenchState";
import { isExampleDocument, isExampleDocumentId } from "./hooks/useWorkspaceDocs";

const PropertiesPanel = lazy(() =>
  import("./components/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel }))
);
const VersionHistoryModal = lazy(() =>
  import("./components/VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal }))
);

interface AppProps {
  client?: LocalCanvasApiPort;
}

export const App: React.FC<AppProps> = ({ client }) => {
  const api = useMemo<LocalCanvasApiPort>(() => client ?? new LocalCanvasApiClient(), [client]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const viewportCenterRef = useRef<(() => { x: number; y: number }) | null>(null);

  const {
    theme,
    resolvedTheme,
    setTheme,
    activeTab,
    setActiveTab,
    selected,
    setSelected,
    clearSelection,
    bottleneckNodeIds,
    setBottleneckNodeIds,
    leftPanel,
    setLeftPanel,
    showMiniMap,
    setShowMiniMap,
    ws,
    models,
    ai,
    mutations,
    history,
    toggleAiDrawer,
    openAiGenerate,
    previewOverlay
  } = useWorkbenchState(api, viewportCenterRef);

  return (
    <div
      data-theme={resolvedTheme}
      className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--p2a-canvas-bg)] text-[var(--p2a-text)]"
    >
      <input
        ref={fileInputRef}
        type="file"
        accept=".yaml,.yml,.json,.drawio,.xml"
        className="hidden"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void ws.handleFileImport(f);
          e.target.value = "";
        }}
      />

      <TopToolbar
        documents={ws.documents.filter((d) => !isExampleDocumentId(d.id))}
        activeDocId={ws.activeDocId}
        activeDocTitle={ws.activeDoc?.meta.title ?? ""}
        revision={ws.revision}
        networkState={ws.networkState}
        catalogMode={ws.catalogMode}
        theme={theme}
        activeTab={activeTab}
        canUndo={history.canUndo}
        canRedo={history.canRedo}
        busy={ws.busy}
        isExampleDoc={isExampleDocument(ws.activeDoc)}
        onSelectDocument={(id) => void ws.loadDocument(id)}
        onRenameDocument={(id, title) => void ws.handleRenameDocument(id, title)}
        onCreateSample={(s, title) => void ws.handleCreateSample(s, title)}
        onSaveCopy={() => void ws.handleSaveCopy()}
        onTriggerImport={() => fileInputRef.current?.click()}
        onOpenAiGenerate={openAiGenerate}
        onUndo={history.handleUndo}
        onRedo={history.handleRedo}
        onThemeChange={setTheme}
        onTabChange={(tab) => {
          setActiveTab(tab);
          if (tab !== "canvas") setLeftPanel(null);
        }}
        onExport={(fmt, scale) => void ws.handleExport(fmt, scale)}
        onOpenVersions={() => history.setVersionsOpen(true)}
        onToggleAiDrawer={toggleAiDrawer}
      />

      <WorkspaceBanners
        browserOffline={ws.browserOffline}
        banner={ws.banner}
        onRetry={() => void ws.refreshAll(ws.activeDocId || undefined)}
        onDismiss={() => ws.setBanner(null)}
      />

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={ws.topoFp}
          data-document-revision={ws.revision}
          className="relative min-w-0 flex-1 overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <>
              <ArchitectureCanvas
                api={api}
                document={ai.isVisualPreview ? ai.proposal!.proposed_document! : ws.activeDoc}
                layout={ai.isVisualPreview ? ai.previewLayout : ws.layout}
                theme={theme}
                resolvedTheme={resolvedTheme}
                selected={selected}
                bottleneckNodeIds={bottleneckNodeIds}
                iconAssetBySlug={ws.iconAssetBySlug}
                catalogEntries={ws.catalogEntries}
                catalogMetadata={ws.catalogMetadata}
                fitSignal={ws.fitSignal}
                showMiniMap={showMiniMap}
                previewDiff={ai.previewDiff}
                previewOverlay={previewOverlay}
                viewportCenterRef={viewportCenterRef}
                onSelect={setSelected}
                onPinElements={(items) => void mutations.handlePinElements(items)}
                onDeleteElements={mutations.handleDeleteElements}
                onQuickConnectService={mutations.handleQuickConnectService}
                onConnectNodes={mutations.handleConnectNodes}
                onLoadSample={() => void ws.handleCreateSample("aws_workload_discovery")}
                onImportFile={() => fileInputRef.current?.click()}
                onOpenAiGenerate={openAiGenerate}
              />

              <CanvasToolDock
                leftPanel={leftPanel}
                showMiniMap={showMiniMap}
                hasSelection={Boolean(selected)}
                hasActiveDoc={Boolean(ws.activeDocId)}
                canUndo={history.canUndo}
                canRedo={history.canRedo}
                busy={ws.busy}
                onToggleLeftPanel={(p) => setLeftPanel((prev) => (prev === p ? null : p))}
                onUndo={history.handleUndo}
                onRedo={history.handleRedo}
                onDeleteSelected={() => {
                  if (selected) mutations.handleDeleteElement(selected.type, selected.id);
                }}
                onAutoLayout={mutations.handleAutoLayout}
                onFitView={ws.triggerFit}
                onToggleMiniMap={() => setShowMiniMap((v) => !v)}
                onToggleInspector={() => {
                  if (selected) setSelected(null);
                }}
              />

              {leftPanel ? (
                <LeftPanelDrawer
                  api={api}
                  leftPanel={leftPanel}
                  resolvedTheme={resolvedTheme}
                  selected={selected}
                  ws={ws}
                  ai={ai}
                  models={models}
                  mutations={mutations}
                  onSelect={setSelected}
                  onTabChange={setLeftPanel}
                  onClose={() => setLeftPanel(null)}
                />
              ) : null}
            </>
          ) : (
            <WorkbenchRouter
              api={api}
              activeTab={activeTab}
              activeDocId={ws.activeDocId}
              bottleneckNodeIds={bottleneckNodeIds}
              onHighlightNodes={(ids) => setBottleneckNodeIds(new Set(ids))}
              onJumpToCanvas={() => setActiveTab("canvas")}
              onApproveDiscoveredDoc={ws.handleApproveDiscoveredDoc}
            />
          )}
        </main>

        {activeTab === "canvas" && selected ? (
          <aside
            aria-label="Properties Inspector Drawer"
            className="p2a-drawer pointer-events-auto absolute top-3 right-3 z-30 flex max-h-[calc(100%-24px)] w-80 flex-col overflow-hidden rounded-2xl border shadow-2xl backdrop-blur-md"
          >
            <Suspense fallback={null}>
              <PropertiesPanel
                document={ws.activeDoc}
                selected={selected}
                busy={ws.busy}
                onClose={clearSelection}
                onUpdateNode={mutations.handleUpdateNode}
                onUpdateContainer={mutations.handleUpdateContainer}
                onDelete={mutations.handleDeleteElement}
              />
            </Suspense>
          </aside>
        ) : null}
      </div>

      {history.versionsOpen ? (
        <Suspense fallback={null}>
          <VersionHistoryModal
            open={history.versionsOpen}
            versions={ws.versions}
            currentRevision={ws.revision}
            busy={ws.busy}
            onClose={() => history.setVersionsOpen(false)}
            onRestore={(vid) => {
              history.setVersionsOpen(false);
              void history.handleRestoreVersion(vid, false);
            }}
          />
        </Suspense>
      ) : null}
    </div>
  );
};
