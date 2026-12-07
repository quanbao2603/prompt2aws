import React, { Suspense, lazy, useCallback, useEffect, useMemo, useRef, useState } from "react";

import { LocalCanvasApiClient, type LocalCanvasApiPort } from "./api/client";
import type { AiProposalDto, FindingAutoFixPreview } from "./api/types";
import type { PreviewDiffSets } from "./canvas/layoutAdapter";
import { ArchitectureCanvas } from "./components/canvas/ArchitectureCanvas";
import { CanvasToolDock } from "./components/canvas/CanvasToolDock";
import { TopToolbar } from "./components/toolbar/TopToolbar";
import { WorkspaceBanners } from "./components/WorkspaceBanners";
import { useWorkbenchState } from "./hooks/useWorkbenchState";
import { isExampleDocument, isExampleDocumentId } from "./hooks/useWorkspaceDocs";

const ToastStack = lazy(() => import("./components/ToastStack").then((m) => ({ default: m.ToastStack })));

const LeftPanelDrawer = lazy(() =>
  import("./components/LeftPanelDrawer").then((m) => ({ default: m.LeftPanelDrawer }))
);
const WorkbenchRouter = lazy(() =>
  import("./components/WorkbenchRouter").then((m) => ({ default: m.WorkbenchRouter }))
);

const PropertiesPanel = lazy(() =>
  import("./components/PropertiesPanel").then((m) => ({ default: m.PropertiesPanel }))
);
const VersionHistoryModal = lazy(() =>
  import("./components/VersionHistoryModal").then((m) => ({ default: m.VersionHistoryModal }))
);
const PageTabsBar = lazy(() => import("./components/canvas/PageTabsBar"));
const QuickSearchModal = lazy(() => import("./components/canvas/QuickSearchModal"));

interface AppProps {
  client?: LocalCanvasApiPort;
}

const formatAutofixDelta = (d: number) =>
  !Number.isFinite(d) || Math.abs(d) < 0.005 ? "$0.00/mo" : `${d > 0 ? "+" : "-"}$${Math.abs(d).toFixed(2)}/mo`;

const DIFF_KEY_MAP: Record<string, keyof PreviewDiffSets> = {
  add_node: "addedNodes", update_node: "updatedNodes", move_node_parent: "updatedNodes", delete_node: "deletedNodes",
  add_container: "addedContainers", update_container: "updatedContainers", delete_container: "deletedContainers",
  add_edge: "addedEdges", update_edge: "updatedEdges", delete_edge: "deletedEdges"
};

function buildAutofixDiff(preview: FindingAutoFixPreview): PreviewDiffSets {
  const s = () => new Set<string>();
  const diff: Record<keyof PreviewDiffSets, Set<string>> = {
    addedNodes: s(), updatedNodes: s(), deletedNodes: s(),
    addedContainers: s(), updatedContainers: s(), deletedContainers: s(),
    addedEdges: s(), updatedEdges: s(), deletedEdges: s()
  };
  for (const op of preview.auto_fix.patch.operations ?? []) {
    const k = DIFF_KEY_MAP[String(op.op ?? "")];
    const id = (typeof op.id === "string" && op.id) || (op.node as { id?: string } | undefined)?.id || (op.container as { id?: string } | undefined)?.id || (op.edge as { id?: string } | undefined)?.id;
    if (k && id) diff[k].add(id);
  }
  return diff;
}

function toAutofixCommitProposal(p: FindingAutoFixPreview, activeDocId: string, revision: number, topoFp: string): AiProposalDto {
  if (p.proposal) {
    return {
      ...p.proposal,
      proposal_id: p.proposal.proposal_id || p.proposal_id || "",
      document_id: p.proposal.document_id ?? p.document_id ?? p.proposal.provenance?.document_id ?? activeDocId
    };
  }
  const docId = p.document_id ?? p.proposed_document.meta.id ?? activeDocId;
  return {
    proposal_id: p.proposal_id ?? `autofix_${p.auto_fix.finding_id}`,
    document_id: docId,
    status: "ready_for_approval",
    rounds_used: 1,
    requires_approval: true,
    committed: false,
    proposed_document: p.proposed_document,
    preview_layout: p.after_layout?.layouts?.[0] ?? null,
    provenance: {
      document_id: docId,
      base_document_revision: p.document_revision ?? p.auto_fix.patch.document_revision ?? revision,
      base_topology_fingerprint: p.auto_fix.patch.base_topology_fingerprint || p.edit_gate_fingerprint || topoFp,
      provider_id: "p2a-well-architected",
      model_id: p.auto_fix.rule_id
    }
  };
}

export const App: React.FC<AppProps> = ({ client }) => {
  const api = useMemo<LocalCanvasApiPort>(() => client ?? new LocalCanvasApiClient(), [client]);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const viewportCenterRef = useRef<(() => { x: number; y: number }) | null>(null);
  const viewportFocusRef = useRef<((x: number, y: number) => void) | null>(null);
  const [quickSearchOpen, setQuickSearchOpen] = useState(false);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuickSearchOpen((v) => !v);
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
    ws,
    models,
    ai,
    mutations,
    history,
    toggleAiDrawer,
    openAiGenerate,
    previewOverlay
  } = useWorkbenchState(api, viewportCenterRef);

  const [autofixPreview, setAutofixPreview] = useState<FindingAutoFixPreview | null>(null);

  useEffect(() => {
    setAutofixPreview(null);
  }, [ws.activeDocId]);

  useEffect(() => {
    if (ai.isVisualPreview) setAutofixPreview(null);
  }, [ai.isVisualPreview]);

  const { clearProposal } = ai;
  const {
    activeDocId: wsDocId,
    revision: wsRevision,
    topoFp: wsTopoFp,
    setBusy: wsSetBusy,
    setRedoStack: wsSetRedoStack,
    refreshAll: wsRefreshAll,
    triggerFit: wsTriggerFit,
    showInfo: wsShowInfo,
    showError: wsShowError
  } = ws;

  const handlePreviewAutofix = useCallback(
    (preview: FindingAutoFixPreview) => {
      clearProposal();
      setAutofixPreview(preview);
      setActiveTab("canvas");
      wsTriggerFit();
    },
    [clearProposal, setActiveTab, wsTriggerFit]
  );

  const handleApproveAutofix = useCallback(async () => {
    if (!autofixPreview) return;
    wsSetBusy(true);
    try {
      const dto = toAutofixCommitProposal(autofixPreview, wsDocId, wsRevision, wsTopoFp);
      const res = await api.commitAiProposal(dto.document_id ?? dto.provenance.document_id ?? wsDocId, dto);
      setAutofixPreview(null);
      wsSetRedoStack([]);
      await wsRefreshAll(res.document.meta.id);
      wsShowInfo(`Committed fix to "${res.document.meta.title}" (rev ${res.document.document_revision}).`);
    } catch (err) {
      wsShowError(err);
    } finally {
      wsSetBusy(false);
    }
  }, [api, autofixPreview, wsDocId, wsRevision, wsTopoFp, wsSetBusy, wsSetRedoStack, wsRefreshAll, wsShowInfo, wsShowError]);

  const autofixLayout = autofixPreview?.after_layout?.layouts?.[0] ?? ws.layout;
  const autofixActive = Boolean(
    !ai.isVisualPreview && autofixPreview && autofixLayout && autofixPreview.proposed_document
  );
  const autofixDiff = useMemo(
    () => (autofixActive && autofixPreview ? buildAutofixDiff(autofixPreview) : undefined),
    [autofixActive, autofixPreview]
  );
  const activePreviewOverlay = ai.isVisualPreview
    ? previewOverlay
    : autofixActive && autofixPreview
      ? {
          active: true,
          summary: `${formatAutofixDelta(autofixPreview.guardrail_preview?.cost_delta?.delta_monthly_usd ?? 0)} · ${autofixPreview.auto_fix.summary}`,
          busy: ws.busy,
          onApprove: () => void handleApproveAutofix(),
          onDiscard: () => setAutofixPreview(null)
        }
      : undefined;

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
          className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        >
          {activeTab === "canvas" ? (
            <>
              <div className="relative min-h-0 flex-1 overflow-hidden">
                <ArchitectureCanvas
                  api={api}
                  document={
                    ai.isVisualPreview
                      ? ai.proposal!.proposed_document!
                      : autofixActive
                        ? autofixPreview!.proposed_document
                        : ws.activeDoc
                  }
                  layout={
                    ai.isVisualPreview ? ai.previewLayout : autofixActive ? autofixLayout : ws.layout
                  }
                  theme={theme}
                  resolvedTheme={resolvedTheme}
                  selected={selected}
                  bottleneckNodeIds={bottleneckNodeIds}
                  iconAssetBySlug={ws.iconAssetBySlug}
                  catalogEntries={ws.catalogEntries}
                  catalogMetadata={ws.catalogMetadata}
                  fitSignal={ws.fitSignal}
                  showMiniMap={showMiniMap}
                  topologyFingerprint={ws.topoFp}
                  previewDiff={ai.isVisualPreview ? ai.previewDiff : autofixDiff}
                  previewOverlay={activePreviewOverlay}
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

              {ws.activeDoc && !ai.isVisualPreview && !autofixActive ? (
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
                onPreviewAutofix={handlePreviewAutofix}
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
            onRestore={(vid) => {
              history.setVersionsOpen(false);
              void history.handleRestoreVersion(vid, false);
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
