import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import { ArchitectureCanvas } from "./components/canvas/ArchitectureCanvas";
import { CanvasToolDock } from "./components/canvas/CanvasToolDock";
import { TopToolbar } from "./components/toolbar/TopToolbar";
import { WorkspaceBanners } from "./components/WorkspaceBanners";
import { usePreviewCoordinator } from "./hooks/usePreviewCoordinator";
import { useWorkbenchState } from "./hooks/useWorkbenchState";
import { isExampleDocument, isExampleDocumentId } from "./hooks/useWorkspaceDocs";

const ToastStack = lazy(() => import("./components/ToastStack").then((m) => ({ default: m.ToastStack })));
const LeftPanelDrawer = lazy(() => import("./components/LeftPanelDrawer").then((m) => ({ default: m.LeftPanelDrawer })));
const WorkbenchRouter = lazy(() => import("./components/WorkbenchRouter").then((m) => ({ default: m.WorkbenchRouter })));
const PropertiesPanel = lazy(() => import("./components/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel })));
const VersionHistoryModal = lazy(() => import("./components/VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal })));
const PageTabsBar = lazy(() => import("./components/canvas/PageTabsBar"));
const QuickSearchModal = lazy(() => import("./components/canvas/QuickSearchModal"));
const McpApprovalInboxModal = lazy(() => import("./components/ai/McpApprovalInboxModal").then((m) => ({ default: m.McpApprovalInboxModal })));
const IacImportPreviewModal = lazy(() => import("./components/IacImportPreviewModal").then((m) => ({ default: m.IacImportPreviewModal })));
const ConflictResolutionModal = lazy(() => import("./components/ConflictResolutionModal").then((m) => ({ default: m.ConflictResolutionModal })));
const ShortcutsModal = lazy(() => import("./components/ShortcutsModal").then((m) => ({ default: m.ShortcutsModal })));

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

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuickSearchOpen((v) => !v);
        return;
      }
      const target = e.target as HTMLElement | null;
      const inField = Boolean(
        target &&
          (target.tagName === "INPUT" ||
            target.tagName === "TEXTAREA" ||
            target.tagName === "SELECT" ||
            target.isContentEditable)
      );
      if (!inField && !e.ctrlKey && !e.metaKey && !e.altKey && e.key === "?") {
        e.preventDefault();
        setShortcutsOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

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
    snapToGrid,
    setSnapToGrid,
    ws,
    models,
    ai,
    mcpInbox,
    mutations,
    history,
    conflictRecovery,
    toggleAiDrawer,
    openAiGenerate,
    sendFindingToAi,
    previewOverlay
  } = useWorkbenchState(api, viewportCenterRef);

  const previews = usePreviewCoordinator({
    api,
    ws,
    ai,
    mcpInbox,
    conflictRecovery,
    previewOverlay,
    setActiveTab
  });

  return (
    <div
      data-theme={resolvedTheme}
      className="flex h-screen w-screen flex-col overflow-hidden bg-[var(--p2a-canvas-bg)] text-[var(--p2a-text)]"
    >
      <input
        ref={fileInputRef}
        type="file"
        accept=".yaml,.yml,.json,.drawio,.xml,.tf,.tf.json,.template,.hcl"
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
        pageCount={ws.activeDoc?.pages.length ?? 1}
        onSelectDocument={(id) => void ws.loadDocument(id)}
        onRenameDocument={(id, title) => void ws.handleRenameDocument(id, title)}
        onDuplicateDocument={(id) => void ws.handleDuplicateDocument(id)}
        onDeleteDocument={(id, rev) => void ws.handleDeleteDocument(id, rev)}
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
        onExportBundle={(fmt, scale) => void ws.handleExportBundle(fmt, scale)}
        onOpenVersions={() => history.setVersionsOpen(true)}
        onToggleAiDrawer={toggleAiDrawer}
        onOpenShortcuts={() => setShortcutsOpen(true)}
        mcpPendingCount={mcpInbox.pendingCount}
        onOpenMcpInbox={() => mcpInbox.setInboxOpen(true)}
      />

      <WorkspaceBanners
        browserOffline={ws.browserOffline}
        banner={ws.banner}
        externalUpdate={mcpInbox.externalUpdate}
        onRetry={() => void ws.refreshAll(ws.activeDocId || undefined)}
        onDismiss={() => ws.setBanner(null)}
        onReloadExternalUpdate={() => void mcpInbox.reloadExternalUpdate()}
        onDismissExternalUpdate={mcpInbox.dismissExternalUpdate}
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
                  api={api}
                  document={previews.previewDocument ?? null}
                  layout={previews.previewLayout}
                  theme={theme}
                  resolvedTheme={resolvedTheme}
                  selected={selected}
                  bottleneckNodeIds={bottleneckNodeIds}
                  iconAssetBySlug={ws.iconAssetBySlug}
                  catalogEntries={ws.catalogEntries}
                  catalogMetadata={ws.catalogMetadata}
                  fitSignal={ws.fitSignal}
                  showMiniMap={showMiniMap}
                  snapToGrid={snapToGrid}
                  busy={ws.busy}
                  topologyFingerprint={ws.topoFp}
                  previewDiff={previews.previewDiff}
                  previewOverlay={
                    previews.activePreviewOverlay
                      ? {
                          ...previews.activePreviewOverlay,
                          leftInset: leftPanel === "ai" ? 432 : leftPanel ? 364 : 76,
                          rightInset: selected ? 344 : 16
                        }
                      : undefined
                  }
                  viewportCenterRef={viewportCenterRef}
                  viewportFocusRef={viewportFocusRef}
                  onSelect={setSelected}
                  onPinElements={(items) => void mutations.handlePinElements(items)}
                  onMoveNodeParent={(nid, pid, pos) => void mutations.handleMoveNodeParent(nid, pid, pos)}
                  onDeleteElements={mutations.handleDeleteElements}
                  onSetEdgeWaypoints={(eid, wps) => void mutations.handleSetEdgeWaypoints(eid, wps)}
                  onAlignSelected={(ids, mode) => void mutations.handleAlignSelected(ids, mode)}
                  onCopySelected={mutations.handleCopySelected}
                  onPasteClipboard={mutations.handlePasteClipboard}
                  onDuplicateSelected={mutations.handleDuplicateSelected}
                  onQuickConnectService={mutations.handleQuickConnectService}
                  onConnectNodes={mutations.handleConnectNodes}
                  onRenameNode={(nid, label) => void mutations.handleUpdateNode(nid, { label })}
                  onRenameContainer={(cid, label) => void mutations.handleUpdateContainer(cid, { label })}
                  onRenameEdge={(eid, label) => void mutations.handleUpdateEdge(eid, { label })}
                  onLoadSample={() => void ws.handleCreateSample("aws_workload_discovery")}
                  onImportFile={() => fileInputRef.current?.click()}
                  onOpenAiGenerate={openAiGenerate}
                />

                <CanvasToolDock
                  leftPanel={leftPanel}
                  showMiniMap={showMiniMap}
                  snapToGrid={snapToGrid}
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
                  onClearPinsAutoLayout={mutations.handleClearPinsAutoLayout}
                  onFitView={ws.triggerFit}
                  onToggleSnapToGrid={() => setSnapToGrid((v) => !v)}
                  onToggleMiniMap={() => setShowMiniMap((v) => !v)}
                  onToggleInspector={() => {
                    if (selected) setSelected(null);
                  }}
                />

                {leftPanel ? (
                  <Suspense fallback={null}>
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
                  </Suspense>
                ) : null}
              </div>

              {ws.activeDoc && !previews.isPreviewActive ? (
                <Suspense fallback={null}>
                  <PageTabsBar
                    pages={ws.activeDoc.pages}
                    activePageId={ws.activePageId}
                    busy={ws.busy}
                    onSelectPage={(pid) => void ws.handleSwitchPage(pid)}
                    onAddPage={(name) => void ws.handleAddPage(name)}
                    onRenamePage={(pid, name) => void ws.handleRenamePage(pid, name)}
                    onDeletePage={(pid, approved) => void ws.handleDeletePage(pid, approved)}
                  />
                </Suspense>
              ) : null}
            </>
          ) : (
            <Suspense fallback={null}>
              <WorkbenchRouter
                api={api}
                activeTab={activeTab}
                activeDocId={ws.activeDocId}
                activePageId={ws.activePageId}
                document={ws.activeDoc}
                topologyFingerprint={ws.topoFp}
                bottleneckNodeIds={bottleneckNodeIds}
                onHighlightNodes={(ids) => setBottleneckNodeIds(new Set(ids))}
                onJumpToCanvas={() => setActiveTab("canvas")}
                onSelectPage={(pid) => void ws.handleSwitchPage(pid)}
                onDocMutated={() => ws.refreshAll(ws.activeDocId || undefined)}
                onApproveDiscoveredDoc={ws.handleApproveDiscoveredDoc}
                onPreviewDiscovery={previews.handlePreviewDiscovery}
                onPreviewAutofix={(p) => void previews.handlePreviewAutofix(p)}
                onSendFindingToAi={sendFindingToAi}
              />
            </Suspense>
          )}
        </main>

        {activeTab === "canvas" && selected ? (
          <aside
            aria-label="Properties Inspector Drawer"
            className="p2a-drawer pointer-events-auto absolute top-3 right-3 z-30 flex max-h-[calc(100%-24px)] w-80 flex-col overflow-hidden rounded-2xl border shadow-lg"
          >
            <Suspense fallback={null}>
              <PropertiesPanel
                document={ws.activeDoc}
                activePageId={ws.activePageId}
                selected={selected}
                busy={ws.busy}
                onClose={clearSelection}
                onUpdateNode={mutations.handleUpdateNode}
                onUpdateContainer={mutations.handleUpdateContainer}
                onUpdateEdge={mutations.handleUpdateEdge}
                onReverseEdge={mutations.handleReverseEdge}
                onResetEdgeWaypoints={(eid) => void mutations.handleSetEdgeWaypoints(eid, [])}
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
            onInspectDiff={(vid) => api.getVersionDiff(ws.activeDocId, vid)}
            onPreviewVersion={(slot) => {
              history.setVersionsOpen(false);
              previews.handlePreviewVersion(slot);
            }}
            onRestore={(vid) => {
              history.setVersionsOpen(false);
              return history.handleRestoreVersion(vid, false);
            }}
          />
        </Suspense>
      ) : null}
      {quickSearchOpen ? (
        <Suspense fallback={null}>
          <QuickSearchModal
            open={quickSearchOpen}
            document={ws.activeDoc}
            activePageId={ws.activePageId}
            layout={ws.layout}
            onClose={() => setQuickSearchOpen(false)}
            onSelectAndFocus={(sel, center) => {
              setSelected(sel);
              if (activeTab !== "canvas") setActiveTab("canvas");
              if (center) {
                setTimeout(() => viewportFocusRef.current?.(center.x, center.y), 0);
              }
            }}
          />
        </Suspense>
      ) : null}

      {mcpInbox.inboxOpen ? (
        <Suspense fallback={null}>
          <McpApprovalInboxModal
            open={mcpInbox.inboxOpen}
            docId={ws.activeDocId}
            currentRevision={ws.revision}
            proposals={mcpInbox.proposals}
            selectedPreview={mcpInbox.mcpPreview}
            busy={ws.busy}
            onClose={() => mcpInbox.setInboxOpen(false)}
            onRefresh={() => void mcpInbox.refreshProposals()}
            onPreview={(pid) => void mcpInbox.previewProposal(pid)}
            onApprove={(pid) => void mcpInbox.approveProposal(pid)}
            onReject={(pid) => void mcpInbox.rejectProposal(pid)}
          />
        </Suspense>
      ) : null}

      {ws.iacImportPreview ? (
        <Suspense fallback={null}>
          <IacImportPreviewModal
            state={ws.iacImportPreview}
            busy={ws.busy}
            onSelectKind={(k) => void ws.handleSelectIacImportKind(k)}
            onApprove={() => void ws.handleApproveIacImport()}
            onClose={ws.closeIacImportPreview}
          />
        </Suspense>
      ) : null}

      {conflictRecovery.conflict ? (
        <Suspense fallback={null}>
          <ConflictResolutionModal
            conflict={conflictRecovery.conflict}
            busy={ws.busy || conflictRecovery.resolving}
            onReloadLatest={async () => {
              await conflictRecovery.reloadLatest();
              previews.clearNonAiMcp();
            }}
            onReloadAndRerunAi={async () => {
              previews.clearNonAiMcp();
              await conflictRecovery.reloadAndRerunAi();
            }}
            onDismiss={conflictRecovery.clearConflict}
          />
        </Suspense>
      ) : null}

      {shortcutsOpen ? (
        <Suspense fallback={null}>
          <ShortcutsModal open={shortcutsOpen} onClose={() => setShortcutsOpen(false)} />
        </Suspense>
      ) : null}

      {ws.toasts.length > 0 ? (
        <Suspense fallback={null}>
          <ToastStack
            toasts={ws.toasts}
            onDismiss={ws.dismissToast}
            onPause={ws.pauseToast}
            onResume={ws.resumeToast}
          />
        </Suspense>
      ) : null}
    </div>
  );
};
