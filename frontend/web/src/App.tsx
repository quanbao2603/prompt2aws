import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import { ArchitectureCanvas } from "./components/canvas/ArchitectureCanvas";
import { CanvasToolDock } from "./components/canvas/CanvasToolDock";
import { TopToolbar } from "./components/toolbar/TopToolbar";
import { WorkspaceBanners } from "./components/WorkspaceBanners";
import { usePreviewCoordinator } from "./hooks/usePreviewCoordinator";
import { useWorkbenchState } from "./hooks/useWorkbenchState";
import { isExampleDocument, isExampleDocumentId } from "./hooks/useWorkspaceDocs";

const LeftPanelDrawer = lazy(() => import("./components/LeftPanelDrawer").then((m) => ({ default: m.LeftPanelDrawer })));
const WorkbenchRouter = lazy(() => import("./components/WorkbenchRouter").then((m) => ({ default: m.WorkbenchRouter })));
const PropertiesPanel = lazy(() => import("./components/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel })));
const PageTabsBar = lazy(() => import("./components/canvas/PageTabsBar"));
const ToastStack = lazy(() => import("./components/ToastStack").then((m) => ({ default: m.ToastStack })));
const McpTokenModal = lazy(() => import("./components/toolbar/McpTokenModal"));
const WorkspaceOverlays = lazy(() => import("./components/WorkspaceOverlays"));

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

interface AppProps {
  client?: LocalCanvasApiPort;
}

export const App: React.FC<AppProps> = ({ client }) => {
  const api = useMemo<LocalCanvasApiPort>(() => client ?? new LocalCanvasApiClient(), [client]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const viewportCenterRef = useRef<(() => { x: number; y: number }) | null>(null);
  const viewportFocusRef = useRef<((x: number, y: number) => void) | null>(null);
  const [quickSearchOpen, setQuickSearchOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [mcpTokenOpen, setMcpTokenOpen] = useState(false);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault(); setQuickSearchOpen((v) => !v); return;
      }
      const t = e.target as HTMLElement | null;
      const inField = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
      if (!inField && !e.ctrlKey && !e.metaKey && !e.altKey && e.key === "?") {
        e.preventDefault(); setShortcutsOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const s = useWorkbenchState(api, viewportCenterRef);
  const {
    theme, resolvedTheme, setTheme, activeTab, setActiveTab, selected, setSelected, clearSelection,
    inspectorOpen, setInspectorOpen,
    bottleneckNodeIds, setBottleneckNodeIds, leftPanel, setLeftPanel, showMiniMap, setShowMiniMap,
    snapToGrid, setSnapToGrid, ws, models, ai, mcpInbox, mutations, history, conflictRecovery,
    toggleAiDrawer, openAiGenerate, sendFindingToAi, previewOverlay
  } = s;
  const previews = usePreviewCoordinator({ api, ws, ai, mcpInbox, conflictRecovery, previewOverlay, setActiveTab });
  const userDocs = useMemo(() => ws.documents.filter((d) => !isExampleDocumentId(d.id)), [ws.documents]);

  const handleGoHome = () => {
    previews.clearAllPreviews();
    clearSelection();
    setLeftPanel(null);
    setActiveTab("canvas");
    setQuickSearchOpen(false);
    setShortcutsOpen(false);
    history.setVersionsOpen(false);
    mcpInbox.setInboxOpen(false);
    void ws.loadDocument("");
  };

  return (
    <div data-theme={resolvedTheme} className="flex h-screen w-screen flex-col overflow-hidden p2a-bg-c p2a-txt">
      <input
        ref={fileInputRef}
        type="file"
        accept=".yaml,.yml,.json,.drawio,.xml,.tf,.tf.json,.template,.hcl"
        className="hidden"
        onChange={(e) => { const f = e.target.files?.[0]; if (f) void ws.handleFileImport(f); e.target.value = ""; }}
      />

      <TopToolbar
        documents={userDocs}
        activeDocId={ws.activeDocId} activeDocTitle={ws.activeDoc?.meta.title ?? ""}
        revision={ws.revision} networkState={ws.networkState} catalogMode={ws.catalogMode}
        theme={theme} activeTab={activeTab} canUndo={history.canUndo} canRedo={history.canRedo}
        busy={ws.busy} isExampleDoc={isExampleDocument(ws.activeDoc)} pageCount={ws.activeDoc?.pages.length ?? 1}
        onSelectDocument={ws.loadDocument}
        onRenameDocument={ws.handleRenameDocument}
        onDuplicateDocument={ws.handleDuplicateDocument}
        onDeleteDocument={ws.handleDeleteDocument}
        onCreateSample={ws.handleCreateSample}
        onSaveCopy={ws.handleSaveCopy}
        onTriggerImport={() => fileInputRef.current?.click()}
        onOpenAiGenerate={openAiGenerate} onUndo={history.handleUndo} onRedo={history.handleRedo}
        onThemeChange={setTheme}
        onTabChange={(tab) => { setActiveTab(tab); if (tab !== "canvas") setLeftPanel(null); }}
        onExport={ws.handleExport}
        onExportBundle={ws.handleExportBundle}
        onCopyExport={ws.handleCopyExport}
        onOpenVersions={() => history.setVersionsOpen(true)} onToggleAiDrawer={toggleAiDrawer}
        onOpenShortcuts={() => setShortcutsOpen(true)}
        onOpenMcpToken={() => setMcpTokenOpen(true)}
        mcpPendingCount={mcpInbox.pendingCount} onOpenMcpInbox={() => mcpInbox.setInboxOpen(true)}
        onGoHome={handleGoHome}
      />

      <WorkspaceBanners
        browserOffline={ws.browserOffline} banner={ws.banner} externalUpdate={mcpInbox.externalUpdate}
        onRetry={() => void ws.refreshAll(ws.activeDocId || undefined)}
        onReloadSession={() => window.location.reload()}
        onDismiss={() => ws.setBanner(null)}
        onReloadExternalUpdate={() => void mcpInbox.reloadExternalUpdate()} onDismissExternalUpdate={mcpInbox.dismissExternalUpdate}
      />

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={ws.topoFp}
          data-document-revision={ws.revision}
          className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <>
              <div className="relative min-h-0 flex-1 overflow-hidden">
                <ArchitectureCanvas
                  api={api} document={previews.previewDocument ?? null} layout={previews.previewLayout}
                  theme={theme} resolvedTheme={resolvedTheme} selected={selected} bottleneckNodeIds={bottleneckNodeIds}
                  recentDocuments={userDocs}
                  iconAssetBySlug={ws.iconAssetBySlug} catalogEntries={ws.catalogEntries} catalogMetadata={ws.catalogMetadata}
                  catalogMode={ws.catalogMode}
                  fitSignal={ws.fitSignal} showMiniMap={showMiniMap} snapToGrid={snapToGrid} busy={ws.busy}
                  topologyFingerprint={ws.topoFp} previewDiff={previews.previewDiff}
                  previewOverlay={previews.activePreviewOverlay ? {
                    ...previews.activePreviewOverlay,
                    leftInset: leftPanel === "ai" ? 432 : leftPanel ? 364 : 76,
                    rightInset: selected && inspectorOpen ? 344 : 16
                  } : undefined}
                  viewportCenterRef={viewportCenterRef} viewportFocusRef={viewportFocusRef} onSelect={setSelected}
                  onPinElements={mutations.handlePinElements}
                  onMoveNodeParent={mutations.handleMoveNodeParent}
                  onReparentNodes={mutations.handleReparentNodes}
                  onDropCatalogEntry={mutations.handleAddCatalogServiceAt}
                  onDropFile={ws.handleFileImport}
                  onClearBottlenecks={() => setBottleneckNodeIds(new Set())}
                  onDeleteElements={mutations.handleDeleteElements}
                  onSetEdgeWaypoints={mutations.handleSetEdgeWaypoints}
                  onAlignSelected={mutations.handleAlignSelected}
                  onCopySelected={mutations.handleCopySelected} onPasteClipboard={mutations.handlePasteClipboard}
                  onDuplicateSelected={mutations.handleDuplicateSelected}
                  onQuickConnectService={mutations.handleQuickConnectService} onConnectNodes={mutations.handleConnectNodes}
                  onRenameNode={(nid, label) => void mutations.handleUpdateNode(nid, { label })}
                  onRenameContainer={(cid, label) => void mutations.handleUpdateContainer(cid, { label })}
                  onRenameEdge={(eid, label) => void mutations.handleUpdateEdge(eid, { label })}
                  onUpdateAnnotationText={(aid, text) => void mutations.handleUpdateAnnotation(aid, { text })}
                  onSelectDocument={ws.loadDocument}
                  onLoadSample={(sid) => void ws.handleCreateSample(sid ?? "aws_workload_discovery")}
                  onImportFile={() => fileInputRef.current?.click()} onOpenAiGenerate={openAiGenerate}
                />

                <CanvasToolDock
                  leftPanel={leftPanel} showMiniMap={showMiniMap} snapToGrid={snapToGrid}
                  hasSelection={Boolean(selected)} inspectorOpen={inspectorOpen} hasActiveDoc={Boolean(ws.activeDocId)}
                  canUndo={history.canUndo} canRedo={history.canRedo} busy={ws.busy}
                  onToggleLeftPanel={(p) => setLeftPanel((prev) => (prev === p ? null : p))}
                  onAddAnnotation={mutations.handleAddAnnotation}
                  onUndo={history.handleUndo} onRedo={history.handleRedo}
                  onDeleteSelected={() => selected && mutations.handleDeleteElement(selected.type, selected.id)}
                  onAutoLayout={mutations.handleAutoLayout} onClearPinsAutoLayout={mutations.handleClearPinsAutoLayout}
                  onFitView={ws.triggerFit} onToggleSnapToGrid={() => setSnapToGrid((v) => !v)}
                  onToggleMiniMap={() => setShowMiniMap((v) => !v)}
                  onToggleInspector={() => selected && setInspectorOpen((v) => !v)}
                />

                {leftPanel ? (
                  <S>
                    <LeftPanelDrawer
                      api={api} leftPanel={leftPanel} resolvedTheme={resolvedTheme} selected={selected}
                      ws={ws} ai={ai} models={models} mutations={mutations}
                      onSelect={setSelected} onFocusPoint={(x, y) => viewportFocusRef.current?.(x, y)}
                      onTabChange={setLeftPanel} onClose={() => setLeftPanel(null)}
                    />
                  </S>
                ) : null}
              </div>

              {ws.activeDoc && !previews.isPreviewActive ? (
                <S>
                  <PageTabsBar
                    pages={ws.activeDoc.pages} activePageId={ws.activePageId} busy={ws.busy}
                    onSelectPage={ws.handleSwitchPage}
                    onAddPage={ws.handleAddPage}
                    onRenamePage={ws.handleRenamePage}
                    onDeletePage={ws.handleDeletePage}
                  />
                </S>
              ) : null}
            </>
          ) : (
            <S>
              <WorkbenchRouter
                api={api} activeTab={activeTab} activeDocId={ws.activeDocId} activePageId={ws.activePageId}
                document={ws.activeDoc} topologyFingerprint={ws.topoFp} bottleneckNodeIds={bottleneckNodeIds}
                onHighlightNodes={(ids) => setBottleneckNodeIds(new Set(ids))}
                onJumpToCanvas={() => setActiveTab("canvas")}
                onSelectPage={ws.handleSwitchPage}
                onDocMutated={() => ws.refreshAll(ws.activeDocId || undefined)}
                onApproveDiscoveredDoc={ws.handleApproveDiscoveredDoc}
                onPreviewDiscovery={previews.handlePreviewDiscovery}
                onPreviewAutofix={previews.handlePreviewAutofix}
                onPreviewDriftToDiagram={previews.handlePreviewDriftToDiagram}
                onSendFindingToAi={sendFindingToAi}
              />
            </S>
          )}
        </main>

        {activeTab === "canvas" && selected && inspectorOpen ? (
          <aside aria-label="Properties Inspector Drawer" className="p2a-drawer p2a-sh pointer-events-auto absolute top-3 right-3 z-30 flex max-h-[calc(100%-24px)] w-80 flex-col overflow-hidden rounded-lg border">
            <S>
              <PropertiesPanel
                document={ws.activeDoc} activePageId={ws.activePageId} selected={selected} busy={ws.busy}
                edgeDescriptionSupported={ws.capabilities?.edge_description}
                maxEdgeDescriptionBytes={ws.capabilities?.max_edge_description_bytes}
                onClose={() => setInspectorOpen(false)}
                onUpdateNode={mutations.handleUpdateNode} onUpdateContainer={mutations.handleUpdateContainer}
                onUpdateEdge={mutations.handleUpdateEdge} onUpdateEdgeRouting={mutations.handleUpdateEdgeRouting}
                onReverseEdge={mutations.handleReverseEdge}
                onResetEdgeWaypoints={(eid) => void mutations.handleSetEdgeWaypoints(eid, [])}
                onUpdateAnnotation={mutations.handleUpdateAnnotation}
                onDelete={mutations.handleDeleteElement}
              />
            </S>
          </aside>
        ) : null}
      </div>

      {ws.toasts.length > 0 ? (
        <S>
          <ToastStack
            toasts={ws.toasts}
            onDismiss={ws.dismissToast}
            onPause={ws.pauseToast}
            onResume={ws.resumeToast}
          />
        </S>
      ) : null}

      {mcpTokenOpen ? (
        <S>
          <McpTokenModal open={mcpTokenOpen} api={api} onClose={() => setMcpTokenOpen(false)} />
        </S>
      ) : null}

      {history.versionsOpen || quickSearchOpen || mcpInbox.inboxOpen || Boolean(ws.iacImportPreview || conflictRecovery.conflict) || shortcutsOpen ? (
        <S>
          <WorkspaceOverlays
            api={api} ws={ws} mcpInbox={mcpInbox} history={history} conflictRecovery={conflictRecovery}
            previews={previews} quickSearchOpen={quickSearchOpen} setQuickSearchOpen={setQuickSearchOpen}
            shortcutsOpen={shortcutsOpen} setShortcutsOpen={setShortcutsOpen}
            activeTab={activeTab} setActiveTab={setActiveTab} setSelected={setSelected} viewportFocusRef={viewportFocusRef}
            onAutoLayout={mutations.handleAutoLayout} onThemeChange={setTheme}
          />
        </S>
      ) : null}
    </div>
  );
};
