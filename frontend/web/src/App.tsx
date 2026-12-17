import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import { ALLOWED_IMPORT_EXTS } from "./api/limits";
import type { ArchitectureDocument } from "./api/types";
import { ArchitectureCanvas, type SelectedElement } from "./components/canvas/ArchitectureCanvas";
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

function locateElementInDocument(
  document: ArchitectureDocument | null,
  elementId: string
): { pageId: string; selected: SelectedElement } | null {
  if (!document || !elementId) return null;
  for (const page of document.pages) {
    if (page.topology.nodes.some((n) => n.id === elementId)) {
      return { pageId: page.id, selected: { type: "node", id: elementId } };
    }
    if (page.topology.containers.some((c) => c.id === elementId)) {
      return { pageId: page.id, selected: { type: "container", id: elementId } };
    }
  }
  return null;
}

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
    inspectorOpen, setInspectorOpen, bottleneckNodeIds, setBottleneckNodeIds, leftPanel, setLeftPanel,
    showMiniMap, setShowMiniMap, snapToGrid, setSnapToGrid, tourOpen, setTourOpen, busy, setBusy, fitSignal, triggerFit,
    catalog, session, doc, docHistory, docActions, refreshAll, syncCatalog,
    models, ai, mcpInbox, mutations, history, conflictRecovery,
    toggleAiDrawer, openAiGenerate, sendFindingToAi, previewOverlay
  } = s;

  const previews = usePreviewCoordinator({
    api, doc, busy, setBusy, triggerFit, refreshAll,
    showInfo: session.showInfo, showError: session.showError,
    onApproveDiscoveredDoc: docActions.handleApproveDiscoveredDoc,
    ai, mcpInbox, conflictRecovery, previewOverlay, setActiveTab
  });
  const userDocs = useMemo(() => doc.documents.filter((d) => !isExampleDocumentId(d.id)), [doc.documents]);

  const handleGoHome = () => {
    previews.clearAllPreviews();
    clearSelection();
    setLeftPanel(null);
    setActiveTab("canvas");
    setQuickSearchOpen(false);
    setShortcutsOpen(false);
    setTourOpen(false);
    history.setVersionsOpen(false);
    mcpInbox.setInboxOpen(false);
    void doc.loadDocument("");
  };

  const handleHighlightNodes = (ids: string[]) => {
    setBottleneckNodeIds(new Set(ids));
    if (activeTab !== "findings" || ids.length === 0) return;
    const match = locateElementInDocument(doc.activeDoc, ids[0]);
    if (!match) return;
    if (match.pageId !== doc.activePageId) doc.handleSwitchPage(match.pageId);
    setSelected(match.selected);
  };

  return (
    <div data-theme={resolvedTheme} className="flex h-screen w-screen flex-col overflow-hidden p2a-bg-c p2a-txt">
      <input
        ref={fileInputRef}
        type="file"
        accept={ALLOWED_IMPORT_EXTS.join(",")}
        className="hidden"
        onChange={(e) => { const f = e.target.files?.[0]; if (f) void docActions.handleFileImport(f); e.target.value = ""; }}
      />

      <TopToolbar
        docState={{
          documents: userDocs, activeDocId: doc.activeDocId, activeDocTitle: doc.activeDoc?.meta.title ?? "",
          revision: doc.revision, isExampleDoc: isExampleDocument(doc.activeDoc), pageCount: doc.activeDoc?.pages.length ?? 1
        }}
        status={{ networkState: catalog.networkState, catalogMode: catalog.catalogMode, busy, mcpPendingCount: mcpInbox.pendingCount }}
        uiState={{ theme, activeTab, canUndo: history.canUndo, canRedo: history.canRedo }}
        docActions={{
          onSelectDocument: doc.loadDocument, onRenameDocument: docActions.handleRenameDocument,
          onDuplicateDocument: docActions.handleDuplicateDocument, onDeleteDocument: docActions.handleDeleteDocument,
          onCreateSample: docActions.handleCreateSample, onSaveCopy: docActions.handleSaveCopy,
          onTriggerImport: () => fileInputRef.current?.click()
        }}
        exportActions={{
          onExport: docActions.handleExport, onExportBundle: docActions.handleExportBundle, onCopyExport: docActions.handleCopyExport
        }}
        navActions={{
          onUndo: history.handleUndo, onRedo: history.handleRedo, onThemeChange: setTheme,
          onTabChange: (tab) => { setActiveTab(tab); if (tab !== "canvas") setLeftPanel(null); },
          onOpenAiGenerate: openAiGenerate, onOpenVersions: () => history.setVersionsOpen(true),
          onToggleAiDrawer: toggleAiDrawer, onOpenShortcuts: () => setShortcutsOpen(true),
          onOpenMcpToken: () => setMcpTokenOpen(true), onOpenMcpInbox: () => mcpInbox.setInboxOpen(true),
          onGoHome: handleGoHome
        }}
      />

      <WorkspaceBanners
        browserOffline={session.browserOffline} banner={session.banner} externalUpdate={mcpInbox.externalUpdate}
        onRetry={() => void refreshAll(doc.activeDocId || undefined)}
        onReloadSession={() => window.location.reload()}
        onDismiss={() => session.setBanner(null)}
        onReloadExternalUpdate={() => void mcpInbox.reloadExternalUpdate()} onDismissExternalUpdate={mcpInbox.dismissExternalUpdate}
      />

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={doc.topoFp}
          data-document-revision={doc.revision}
          className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <>
              <div className="relative min-h-0 flex-1 overflow-hidden">
                <ArchitectureCanvas
                  api={api}
                  document={previews.previewDocument ?? null}
                  layout={previews.previewLayout}
                  catalog={{
                    iconAssetBySlug: catalog.iconAssetBySlug, entries: catalog.catalogEntries,
                    metadata: catalog.catalogMetadata, mode: catalog.catalogMode
                  }}
                  display={{ theme, resolvedTheme, fitSignal, showMiniMap, snapToGrid, busy, topologyFingerprint: doc.topoFp }}
                  selection={{ selected, bottleneckNodeIds, onSelect: setSelected, onClearBottlenecks: () => setBottleneckNodeIds(new Set()) }}
                  preview={{
                    diff: previews.previewDiff,
                    overlay: previews.activePreviewOverlay ? {
                      ...previews.activePreviewOverlay,
                      leftInset: leftPanel === "ai" ? 432 : leftPanel ? 364 : 76,
                      rightInset: selected && inspectorOpen ? 344 : 16
                    } : undefined
                  }}
                  viewportRefs={{ centerRef: viewportCenterRef, focusRef: viewportFocusRef }}
                  mutations={{
                    onPinElements: mutations.handlePinElements, onMoveNodeParent: mutations.handleMoveNodeParent,
                    onReparentNodes: mutations.handleReparentNodes, onDropCatalogEntry: mutations.handleAddCatalogServiceAt,
                    onDropFile: docActions.handleFileImport, onDeleteElements: mutations.handleDeleteElements,
                    onSetEdgeWaypoints: mutations.handleSetEdgeWaypoints, onAlignSelected: mutations.handleAlignSelected,
                    onCopySelected: mutations.handleCopySelected, onPasteClipboard: mutations.handlePasteClipboard,
                    onDuplicateSelected: mutations.handleDuplicateSelected,
                    onQuickConnectService: mutations.handleQuickConnectService, onConnectNodes: mutations.handleConnectNodes,
                    onRenameNode: (nid, label) => void mutations.handleUpdateNode(nid, { label }),
                    onRenameContainer: (cid, label) => void mutations.handleUpdateContainer(cid, { label }),
                    onRenameEdge: (eid, label) => void mutations.handleUpdateEdge(eid, { label }),
                    onUpdateAnnotationText: (aid, text) => void mutations.handleUpdateAnnotation(aid, { text })
                  }}
                  emptyState={{
                    recentDocuments: userDocs, onSelectDocument: doc.loadDocument,
                    onLoadSample: (sid) => void docActions.handleCreateSample(sid ?? "aws_workload_discovery"),
                    onImportFile: () => fileInputRef.current?.click(), onOpenAiGenerate: openAiGenerate
                  }}
                />

                <CanvasToolDock
                  leftPanel={leftPanel} showMiniMap={showMiniMap} snapToGrid={snapToGrid}
                  hasSelection={Boolean(selected)} inspectorOpen={inspectorOpen} hasActiveDoc={Boolean(doc.activeDocId)}
                  canUndo={history.canUndo} canRedo={history.canRedo} busy={busy}
                  theme={theme} onThemeChange={setTheme}
                  onToggleLeftPanel={(p) => setLeftPanel((prev) => (prev === p ? null : p))}
                  onAddAnnotation={mutations.handleAddAnnotation}
                  onUndo={history.handleUndo} onRedo={history.handleRedo}
                  onDeleteSelected={() => selected && mutations.handleDeleteElement(selected.type, selected.id)}
                  onAutoLayout={mutations.handleAutoLayout} onClearPinsAutoLayout={mutations.handleClearPinsAutoLayout}
                  onFitView={triggerFit} onToggleSnapToGrid={() => setSnapToGrid((v) => !v)}
                  onToggleMiniMap={() => setShowMiniMap((v) => !v)}
                  onToggleInspector={() => selected && setInspectorOpen((v) => !v)}
                  onStartTour={() => { setActiveTab("canvas"); setTourOpen(true); }}
                />

                {leftPanel ? (
                  <S>
                    <LeftPanelDrawer
                      api={api} leftPanel={leftPanel} resolvedTheme={resolvedTheme} selected={selected}
                      doc={{ activeDocId: doc.activeDocId, activeDoc: doc.activeDoc, layout: doc.layout, activePageId: doc.activePageId, busy }}
                      catalog={{ catalogEntries: catalog.catalogEntries, catalogMetadata: catalog.catalogMetadata, catalogMode: catalog.catalogMode, catalogRevision: catalog.catalogRevision, onSyncCatalog: syncCatalog }}
                      aiSlice={{
                        busy: ai.aiBusy,
                        modeState: { mode: ai.aiMode, onModeChange: ai.setAiMode },
                        modelConfig: {
                          sessionModels: models.sessionModels, selectedModelKey: models.selectedModelKey,
                          hiddenBuiltins: models.hiddenBuiltins, onSelectModelKey: models.setSelectedModelKey,
                          onHiddenBuiltinsChange: models.setHiddenBuiltins, onSaveModel: models.handleSaveSessionModel,
                          onDeleteModel: models.handleDeleteSessionModel, onTestModel: models.handleTestSessionModel
                        },
                        proposalState: {
                          proposal: ai.proposal, visualPreviewActive: ai.visualPreviewActive,
                          activePreviewPageId: ai.activePreviewPageId, progressEvents: ai.aiProgressEvents,
                          onSelectPreviewPage: ai.setActivePreviewPageId, onToggleVisualPreview: ai.setVisualPreviewActive,
                          onRunProposal: (opts) => ai.handleRunAiProposal(opts), onDistillSpec: ai.handleDistillSpec,
                          onCancelRequest: ai.cancelActiveRequest, onApproveCommit: () => void ai.handleApproveCommit(),
                          onDiscardProposal: ai.clearProposal
                        },
                        chatState: { chatHistory: ai.chatHistory, onAppendChatEntry: ai.appendChatEntry, onClearHistory: () => void ai.clearHistory() },
                        prefill: { prompt: ai.prefillPrompt, onConsumed: ai.clearPrefillPrompt }
                      }}
                      onAddCatalogService={mutations.handleAddCatalogService}
                      onSelect={setSelected} onFocusPoint={(x, y) => viewportFocusRef.current?.(x, y)}
                      onTabChange={setLeftPanel} onClose={() => setLeftPanel(null)}
                    />
                  </S>
                ) : null}
              </div>

              {doc.activeDoc && !previews.isPreviewActive ? (
                <S>
                  <PageTabsBar
                    pages={doc.activeDoc.pages} activePageId={doc.activePageId} busy={busy}
                    onSelectPage={doc.handleSwitchPage}
                    onAddPage={docActions.handleAddPage}
                    onRenamePage={docActions.handleRenamePage}
                    onDeletePage={docActions.handleDeletePage}
                  />
                </S>
              ) : null}
            </>
          ) : (
            <S>
              <WorkbenchRouter
                api={api} activeTab={activeTab} activeDocId={doc.activeDocId} activePageId={doc.activePageId}
                document={doc.activeDoc} topologyFingerprint={doc.topoFp} bottleneckNodeIds={bottleneckNodeIds}
                onHighlightNodes={handleHighlightNodes}
                onJumpToCanvas={() => setActiveTab("canvas")}
                onSelectPage={doc.handleSwitchPage}
                onDocMutated={() => refreshAll(doc.activeDocId || undefined)}
                onApproveDiscoveredDoc={docActions.handleApproveDiscoveredDoc}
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
                document={doc.activeDoc} activePageId={doc.activePageId} selected={selected} busy={busy}
                edgeDescriptionSupported={catalog.capabilities?.edge_description}
                maxEdgeDescriptionBytes={catalog.capabilities?.max_edge_description_bytes}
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

      {session.toasts.length > 0 ? (
        <S>
          <ToastStack
            toasts={session.toasts}
            onDismiss={session.dismissToast}
            onPause={session.pauseToast}
            onResume={session.resumeToast}
          />
        </S>
      ) : null}

      {mcpTokenOpen ? (
        <S>
          <McpTokenModal open={mcpTokenOpen} api={api} onClose={() => setMcpTokenOpen(false)} />
        </S>
      ) : null}

      {history.versionsOpen || quickSearchOpen || mcpInbox.inboxOpen || Boolean(docActions.iacImportPreview || conflictRecovery.conflict) || shortcutsOpen || tourOpen ? (
        <S>
          <WorkspaceOverlays
            api={api}
            doc={{
              activeDocId: doc.activeDocId, activeDoc: doc.activeDoc, activePageId: doc.activePageId,
              layout: doc.layout, revision: doc.revision, busy, triggerFit,
              handleExport: docActions.handleExport, handleSwitchPage: doc.handleSwitchPage
            }}
            iacImport={{
              preview: docActions.iacImportPreview,
              onSelectKind: (k) => void docActions.handleSelectIacImportKind(k),
              onApprove: () => void docActions.handleApproveIacImport(),
              onClose: docActions.closeIacImportPreview
            }}
            mcpInbox={mcpInbox}
            history={{ versionsOpen: history.versionsOpen, setVersionsOpen: history.setVersionsOpen, versions: docHistory.versions, handleRestoreVersion: history.handleRestoreVersion }}
            conflictRecovery={conflictRecovery}
            previews={previews}
            quickSearchOpen={quickSearchOpen} setQuickSearchOpen={setQuickSearchOpen}
            shortcutsOpen={shortcutsOpen} setShortcutsOpen={setShortcutsOpen}
            tourOpen={tourOpen} setTourOpen={setTourOpen}
            activeTab={activeTab} setActiveTab={setActiveTab} setSelected={setSelected} viewportFocusRef={viewportFocusRef}
            onAutoLayout={mutations.handleAutoLayout} onThemeChange={setTheme}
          />
        </S>
      ) : null}
    </div>
  );
};
