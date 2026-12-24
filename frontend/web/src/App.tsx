import React, { Suspense, lazy, useEffect, useMemo, useRef } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import { ALLOWED_IMPORT_EXTS } from "./api/limits";
import type { ArchitecturePage } from "./api/types";
import { CanvasWorkbenchBody } from "./components/shell/CanvasWorkbenchBody";
import { TopToolbar } from "./components/toolbar/TopToolbar";
import { locateElementInDocument, useAppShellUiState } from "./hooks/useAppShellUiState";
import { usePreviewCoordinator } from "./hooks/canvas/usePreviewCoordinator";
import { useWorkbenchState } from "./hooks/useWorkbenchState";
import { isExampleDocument, isExampleDocumentId } from "./hooks/document/useWorkspaceDocs";

const WorkbenchRouter = lazy(() => import("./components/shell/WorkbenchRouter").then((m) => ({ default: m.WorkbenchRouter })));
const PropertiesPanel = lazy(() => import("./components/inspector/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel })));
const WorkspaceBanners = lazy(() =>
  import("./components/shell/WorkspaceBanners").then((m) => ({ default: m.WorkspaceBanners }))
);
const AppModalStack = lazy(() => import("./components/modals/AppModalStack").then((m) => ({ default: m.AppModalStack })));

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

const EMPTY_HOME_PAGES: ArchitecturePage[] = [
  {
    id: "page_main",
    name: "Architecture",
    direction: "LR",
    profiles: ["aws"],
    topology: { containers: [], nodes: [], edges: [], annotations: [] }
  }
];

interface AppProps {
  client?: LocalCanvasApiPort;
}

export const App: React.FC<AppProps> = ({ client }) => {
  const api = useMemo<LocalCanvasApiPort>(() => client ?? new LocalCanvasApiClient(), [client]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const viewportCenterRef = useRef<(() => { x: number; y: number }) | null>(null);
  const viewportFocusRef = useRef<((x: number, y: number) => void) | null>(null);

  const s = useWorkbenchState(api, viewportCenterRef);
  const {
    theme, resolvedTheme, setTheme, activeTab, setActiveTab, selected, setSelected, clearSelection,
    inspectorOpen, setInspectorOpen, bottleneckNodeIds, setBottleneckNodeIds, setLeftPanel,
    askPanelOpen, setAskPanelOpen, tourOpen, setTourOpen, busy, setBusy, triggerFit,
    catalog, session, doc, docHistory, docActions, refreshAll,
    models, ai, mcpInbox, mutations, history, conflictRecovery,
    sendFindingToAi, previewOverlay
  } = s;

  const shell = useAppShellUiState({ activeDocId: doc.activeDocId, activeTab, tourOpen });
  const activeTourReveal = tourOpen ? shell.tourReveal : null;
  const availableUpdate = !shell.updateBannerDismissed && shell.updateStatus?.update_available
    ? shell.updateStatus
    : null;

  useEffect(() => {
    let cancelled = false;
    void api.checkAppUpdate?.(false)
      .then((res) => {
        if (!cancelled && res) shell.setUpdateStatus(res);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [api, shell.setUpdateStatus]);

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
    setAskPanelOpen(false);
    setActiveTab("canvas", { skipUrlSync: true });
    shell.resetForGoHome();
    history.setVersionsOpen(false);
    mcpInbox.setInboxOpen(false);
    void doc.loadDocument("", { home: true, tab: "canvas", pushHistory: true });
  };

  const handleHighlightNodes = (ids: string[]) => {
    setBottleneckNodeIds(new Set(ids));
    if (activeTab !== "findings" || ids.length === 0) return;
    const match = locateElementInDocument(doc.activeDoc, ids[0]);
    if (!match) return;
    if (match.pageId !== doc.activePageId) doc.handleSwitchPage(match.pageId);
    setSelected(match.selected);
  };

  const hasAnyModal =
    session.toasts.length > 0 || shell.mcpTokenOpen || shell.updateModalOpen || shell.aiModelsOpen || shell.awsImportOpen ||
    history.versionsOpen || shell.quickSearchOpen || mcpInbox.inboxOpen ||
    Boolean(docActions.iacImportPreview || conflictRecovery.conflict) || shell.shortcutsOpen || tourOpen;

  return (
    <div data-theme={resolvedTheme} className="flex h-screen w-screen flex-col overflow-hidden p2a-bg-c p2a-txt">
      <input
        ref={fileInputRef} type="file" accept={ALLOWED_IMPORT_EXTS.join(",")} className="hidden"
        onChange={(e) => { const f = e.target.files?.[0]; if (f) void docActions.handleFileImport(f); e.target.value = ""; }}
      />

      <TopToolbar
        docState={{
          documents: userDocs, activeDocId: doc.activeDocId, activeDocTitle: doc.activeDoc?.meta.title ?? "",
          revision: doc.revision, isExampleDoc: isExampleDocument(doc.activeDoc), pageCount: doc.activeDoc?.pages.length ?? 1
        }}
        status={{
          busy,
          customModelCount: models.sessionModels.length,
          updateAvailable: Boolean(shell.updateStatus?.update_available),
          updateLatestVersion: shell.updateStatus?.latest_version ?? null
        }}
        uiState={{ theme, activeTab, tourReveal: activeTourReveal }}
        docActions={{
          onSelectDocument: (id) => doc.loadDocument(id, { pushHistory: true }), onRenameDocument: docActions.handleRenameDocument,
          onDuplicateDocument: docActions.handleDuplicateDocument, onDeleteDocument: docActions.handleDeleteDocument,
          onCreateSample: docActions.handleCreateSample, onSaveCopy: docActions.handleSaveCopy,
          onTriggerImport: () => fileInputRef.current?.click()
        }}
        exportActions={{
          onExport: docActions.handleExport,
          onExportBundle: docActions.handleExportBundle,
          onCopyExport: docActions.handleCopyExport,
          onOpenArchitectureSpec: () => shell.setSpecModalOpen(true)
        }}
        navActions={{
          onThemeChange: setTheme,
          onTabChange: (tab) => {
            setActiveTab(tab);
            if (tab !== "canvas") { setLeftPanel(null); setAskPanelOpen(false); shell.collapseCanvasOverlays(); }
          },
          onOpenAiModels: () => shell.setAiModelsOpen(true),
          onOpenUpdateModal: () => shell.setUpdateModalOpen(true),
          onGoHome: handleGoHome
        }}
        templates={{
          iconLoader: catalog.catalogMode === "with-assets" ? api : null,
          catalogRevision: catalog.catalogRevision,
          listSamples: api.listSamples
        }}
      />

      {session.browserOffline || Boolean(session.banner) || Boolean(mcpInbox.externalUpdate) || Boolean(availableUpdate) ? (
        <S>
          <WorkspaceBanners
            browserOffline={session.browserOffline} banner={session.banner} externalUpdate={mcpInbox.externalUpdate}
            availableUpdate={availableUpdate}
            onRetry={() => void refreshAll(doc.activeDocId || undefined)}
            onReloadSession={() => window.location.reload()}
            onDismiss={() => session.setBanner(null)}
            onReloadExternalUpdate={() => void mcpInbox.reloadExternalUpdate()} onDismissExternalUpdate={mcpInbox.dismissExternalUpdate}
            onOpenUpdateModal={() => shell.setUpdateModalOpen(true)}
            onDismissUpdate={() => shell.setUpdateBannerDismissed(true)}
          />
        </S>
      ) : null}

      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <main
          aria-label="Architecture Workspace"
          data-topology-fingerprint={doc.topoFp}
          data-document-revision={doc.revision}
          data-blank-home={doc.activeDoc ? "false" : "true"}
          className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <CanvasWorkbenchBody
              api={api} wb={s} previews={previews} shell={shell}
              activeTourReveal={activeTourReveal} emptyHomePages={EMPTY_HOME_PAGES}
              viewportCenterRef={viewportCenterRef} viewportFocusRef={viewportFocusRef}
            />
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
                sessionModels={models.sessionModels}
                selectedModelKey={models.selectedModelKey}
                onSelectModelKey={models.setSelectedModelKey}
                onOpenApiKeys={() => shell.setAiModelsOpen(true)}
                documents={doc.documents}
                onOpenAwsImport={() => shell.setAwsImportOpen(true)}
              />
            </S>
          )}
        </main>

        {activeTab === "canvas" && selected && inspectorOpen && !askPanelOpen ? (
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

      {hasAnyModal ? (
        <S>
          <AppModalStack
            api={api}
            mcpTokenOpen={shell.mcpTokenOpen} setMcpTokenOpen={shell.setMcpTokenOpen}
            updateModalOpen={shell.updateModalOpen} setUpdateModalOpen={shell.setUpdateModalOpen}
            updateStatus={shell.updateStatus} setUpdateStatus={shell.setUpdateStatus}
            aiModelsOpen={shell.aiModelsOpen} setAiModelsOpen={shell.setAiModelsOpen}
            awsImportOpen={shell.awsImportOpen} setAwsImportOpen={shell.setAwsImportOpen}
            quickSearchOpen={shell.quickSearchOpen} setQuickSearchOpen={shell.setQuickSearchOpen}
            shortcutsOpen={shell.shortcutsOpen} setShortcutsOpen={shell.setShortcutsOpen}
            setTourReveal={shell.setTourReveal} viewportFocusRef={viewportFocusRef}
            activeTab={activeTab} setActiveTab={setActiveTab} setSelected={setSelected}
            setTheme={setTheme} triggerFit={triggerFit} refreshAll={refreshAll}
            session={session} doc={doc} docHistory={docHistory} docActions={docActions}
            models={models} ai={ai} mcpInbox={mcpInbox} history={history}
            conflictRecovery={conflictRecovery} previews={previews}
            handleAutoLayout={mutations.handleAutoLayout} busy={busy}
            pages={doc.activeDoc ? doc.activeDoc.pages : EMPTY_HOME_PAGES}
            tourOpen={tourOpen} setTourOpen={setTourOpen}
          />
        </S>
      ) : null}
    </div>
  );
};
