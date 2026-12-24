import React, { Suspense, lazy } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import type { ArchitecturePage } from "../../api/types";
import type { useAppShellUiState } from "../../hooks/useAppShellUiState";
import type { usePreviewCoordinator } from "../../hooks/canvas/usePreviewCoordinator";
import type { useWorkbenchState } from "../../hooks/useWorkbenchState";
import { isExampleDocument } from "../../hooks/document/useWorkspaceDocs";
import { ArchitectureCanvas } from "../canvas/ArchitectureCanvas";
import { CanvasToolDock } from "../canvas/controls/CanvasToolDock";

const LeftPanelDrawer = lazy(() => import("./LeftPanelDrawer").then((m) => ({ default: m.LeftPanelDrawer })));
const AskAiDrawer = lazy(() => import("../ai/AskAiDrawer"));
const PageTabsBar = lazy(() => import("../canvas/controls/PageTabsBar"));
const CanvasFeatureOverlays = lazy(() =>
  import("../modals/CanvasFeatureOverlays").then((m) => ({ default: m.CanvasFeatureOverlays }))
);
const CollabRuntimeHost = lazy(() =>
  import("../collab/CollabRuntimeHost").then((m) => ({ default: m.CollabRuntimeHost }))
);
const LaserPointerOverlay = lazy(() => import("../canvas/overlays/LaserPointerOverlay").then((m) => ({ default: m.LaserPointerOverlay })));

const S: React.FC<{ children: React.ReactNode }> = ({ children }) => <Suspense fallback={null}>{children}</Suspense>;

export interface CanvasWorkbenchBodyProps {
  api: LocalCanvasApiPort;
  wb: ReturnType<typeof useWorkbenchState>;
  previews: ReturnType<typeof usePreviewCoordinator>;
  shell: ReturnType<typeof useAppShellUiState>;
  activeTourReveal: import("../tour/tourSteps").TourRevealTarget;
  emptyHomePages: ArchitecturePage[];
  viewportCenterRef: React.MutableRefObject<(() => { x: number; y: number }) | null>;
  viewportFocusRef: React.MutableRefObject<((x: number, y: number) => void) | null>;
}

export const CanvasWorkbenchBody: React.FC<CanvasWorkbenchBodyProps> = ({
  api,
  wb,
  previews,
  shell,
  activeTourReveal,
  emptyHomePages,
  viewportCenterRef,
  viewportFocusRef
}) => {
  const {
    theme, resolvedTheme, setActiveTab, selected, setSelected,
    bottleneckNodeIds, setBottleneckNodeIds, leftPanel, setLeftPanel, askPanelOpen, setAskPanelOpen,
    showMiniMap, setShowMiniMap, setTourOpen, busy, fitSignal, triggerFit,
    catalog, session, doc, docActions, refreshAll, syncCatalog, models, ai, mcpInbox, mutations, history
  } = wb;
  const inspectorOpen = wb.inspectorOpen;

  return (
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
          display={{
            theme, resolvedTheme, fitSignal, showMiniMap, busy, topologyFingerprint: doc.topoFp,
            nodeDisplayMode: shell.nodeDisplayMode, animateEdges: shell.animateEdges,
            playback: shell.playbackOverlay,
            ministackBadges: shell.ministackBadges,
            onOpenMinistackConsole: (nodeId: string) =>
              shell.openMinistackConsoleForNode(nodeId, doc.activeDoc, doc.activePageId)
          }}
          selection={{ selected, bottleneckNodeIds, onSelect: setSelected, onClearBottlenecks: () => setBottleneckNodeIds(new Set()) }}
          preview={{
            diff: previews.previewDiff,
            overlay: previews.activePreviewOverlay ? {
              ...previews.activePreviewOverlay,
              leftInset: leftPanel === "ai" ? 536 : leftPanel ? 364 : 76,
              rightInset: askPanelOpen ? 464 : selected && inspectorOpen ? 344 : 16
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
          collab={{
            active: shell.collabBridge.connected,
            activePageId: doc.activePageId,
            remoteCursors: shell.collabBridge.remoteCursors,
            onPointerMove: shell.collabBridge.sendPointer,
            onPointerLeave: shell.collabBridge.clearPointer
          }}
        />
        {shell.laserActive ? <S><LaserPointerOverlay active={shell.laserActive} onExit={() => shell.setLaserActive(false)} /></S> : null}

        {shell.specModalOpen || shell.mermaidModalOpen || shell.playbackOpen || shell.ministackOpen || shell.ministackConsoleTarget !== null ? (
          <S>
            <CanvasFeatureOverlays
              api={api}
              docId={doc.activeDocId}
              docTitle={doc.activeDoc?.meta.title ?? doc.activeDocId}
              activePageId={doc.activePageId}
              document={doc.activeDoc}
              revision={doc.revision}
              documents={doc.documents}
              specModalOpen={shell.specModalOpen}
              onCloseSpecModal={() => shell.setSpecModalOpen(false)}
              mermaidModalOpen={shell.mermaidModalOpen}
              onCloseMermaidModal={() => shell.setMermaidModalOpen(false)}
              isBlankActiveDoc={
                Boolean(doc.activeDoc) &&
                !isExampleDocument(doc.activeDoc) &&
                doc.activeDoc!.pages.length === 1 &&
                (doc.activeDoc!.pages[0]?.topology.nodes.length ?? 0) === 0 &&
                (doc.activeDoc!.pages[0]?.topology.edges.length ?? 0) === 0
              }
              onMermaidSaved={async (savedId) => {
                await refreshAll(savedId);
                setActiveTab("canvas");
                triggerFit();
              }}
              onNotice={session.showInfo}
              onError={session.showError}
              playbackOpen={shell.playbackOpen}
              onPlaybackOverlayChange={shell.setPlaybackOverlay}
              onClosePlayback={() => {
                shell.setPlaybackOpen(false);
                shell.setPlaybackOverlay(null);
              }}
              ministackOpen={shell.ministackOpen}
              onCloseMinistack={() => shell.setMinistackOpen(false)}
              ministackEndpoint={shell.ministackEndpoint}
              ministackRegion={shell.ministackRegion}
              onMinistackConfigChange={(ep, reg) => {
                shell.setMinistackEndpoint(ep);
                shell.setMinistackRegion(reg);
              }}
              onMinistackBadgesChange={shell.setMinistackBadges}
              onOpenConsoleForTarget={shell.setMinistackConsoleTarget}
              ministackConsoleTarget={shell.ministackConsoleTarget}
              onCloseConsole={() => shell.setMinistackConsoleTarget(null)}
            />
          </S>
        ) : null}

        <CanvasToolDock
          leftPanel={leftPanel} showMiniMap={showMiniMap}
          hasSelection={Boolean(selected)} hasActiveDoc={Boolean(doc.activeDocId)}
          laserActive={shell.laserActive} onToggleLaser={() => shell.setLaserActive((v) => !v)}
          canUndo={history.canUndo} canRedo={history.canRedo} busy={busy}
          theme={theme} onThemeChange={wb.setTheme}
          onToggleLeftPanel={(p) => setLeftPanel((prev) => (prev === p ? null : p))}
          askPanelOpen={askPanelOpen} onToggleAskPanel={() => setAskPanelOpen((v) => !v)}
          mcpPendingCount={mcpInbox.pendingCount}
          onOpenMcpInbox={() => mcpInbox.setInboxOpen(true)}
          onOpenMcpToken={() => shell.setMcpTokenOpen(true)}
          awsImportOpen={shell.awsImportOpen}
          onOpenAwsImport={() => shell.setAwsImportOpen(true)}
          onOpenMermaidImport={() => shell.setMermaidModalOpen(true)}
          updateAvailable={Boolean(shell.updateStatus?.update_available)}
          updateLatestVersion={shell.updateStatus?.latest_version ?? null}
          onOpenUpdateModal={() => shell.setUpdateModalOpen(true)}
          ministackOpen={shell.ministackOpen}
          onOpenMinistack={() => { setAskPanelOpen(false); shell.setMinistackOpen((v) => !v); }}
          nodeDisplayMode={shell.nodeDisplayMode}
          onNodeDisplayModeChange={shell.setNodeDisplayMode}
          animateEdges={shell.animateEdges}
          onToggleAnimateEdges={() => shell.setAnimateEdges((v) => !v)}
          playbackOpen={shell.playbackOpen}
          onTogglePlayback={() => shell.setPlaybackOpen((v) => !v)}
          tourReveal={activeTourReveal}
          collabOpen={shell.collabOpen}
          collabConnected={shell.collabBridge.connected}
          onToggleCollab={() => { shell.setCollabMounted(true); shell.setCollabOpen((v) => !v); }}
          collabPopover={
            shell.collabMounted ? (
              <S>
                <CollabRuntimeHost
                  open={shell.collabOpen}
                  api={api}
                  doc={{
                    activeDocId: doc.activeDocId,
                    activeDoc: doc.activeDoc,
                    activePageId: doc.activePageId,
                    topoFp: doc.topoFp,
                    latestDocRef: doc.latestDocRef,
                    documents: doc.documents,
                    enqueueWrite: doc.enqueueWrite
                  }}
                  refreshAll={refreshAll}
                  showInfo={session.showInfo}
                  showError={session.showError}
                  onClose={() => shell.setCollabOpen(false)}
                  onBridgeUpdate={shell.setCollabBridge}
                />
              </S>
            ) : null
          }
          onAddAnnotation={mutations.handleAddAnnotation}
          onUndo={history.handleUndo} onRedo={history.handleRedo}
          onDeleteSelected={() => selected && mutations.handleDeleteElement(selected.type, selected.id)}
          onAutoLayout={mutations.handleAutoLayout} onClearPinsAutoLayout={mutations.handleClearPinsAutoLayout}
          onFitView={triggerFit}
          onToggleMiniMap={() => setShowMiniMap((v) => !v)}
          onStartTour={() => {
            setActiveTab("canvas");
            setLeftPanel(null);
            setAskPanelOpen(false);
            shell.collapseCanvasOverlays();
            setTourOpen(true);
          }}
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
                  onSelectModelKey: models.setSelectedModelKey, onSaveModel: models.handleSaveSessionModel,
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
                chatState: { chatHistory: ai.buildChatHistory, onAppendChatEntry: ai.appendChatEntry, onClearHistory: () => void ai.clearBuildHistory() },
                prefill: { prompt: ai.prefillPrompt, onConsumed: ai.clearPrefillPrompt }
              }}
              onAddCatalogService={mutations.handleAddCatalogService}
              onSelect={setSelected} onFocusPoint={(x, y) => viewportFocusRef.current?.(x, y)}
              onTabChange={setLeftPanel} onClose={() => setLeftPanel(null)}
            />
          </S>
        ) : null}

        {askPanelOpen ? (
          <aside aria-label="Ask AI Drawer" className="p2a-drawer p2a-sh pointer-events-auto absolute top-3 right-3 bottom-3 z-30 flex w-[440px] max-w-[calc(100vw-80px)] flex-col overflow-hidden rounded-lg border">
            <S>
              <AskAiDrawer
                hasActiveDoc={Boolean(doc.activeDocId)} selected={selected} busy={ai.askBusy}
                sessionModels={models.sessionModels} selectedModelKey={models.selectedModelKey}
                chatHistory={ai.askChatHistory} progressEvents={ai.askProgressEvents}
                onSelectModelKey={models.setSelectedModelKey} onAskQuestion={(opts) => ai.handleAskQuestion(opts)}
                onCancel={ai.cancelAskRequest} onClearHistory={() => void ai.clearAskHistory()}
                onClose={() => setAskPanelOpen(false)}
              />
            </S>
          </aside>
        ) : null}
      </div>

      {!previews.isPreviewActive ? (
        <S>
          <PageTabsBar pages={doc.activeDoc ? doc.activeDoc.pages : emptyHomePages} activePageId={doc.activeDoc ? doc.activePageId : "page_main"}
            busy={busy} onSelectPage={doc.handleSwitchPage} onAddPage={docActions.handleAddPage}
            onRenamePage={docActions.handleRenamePage} onDeletePage={docActions.handleDeletePage} />
        </S>
      ) : null}
    </>
  );
};

export default CanvasWorkbenchBody;
