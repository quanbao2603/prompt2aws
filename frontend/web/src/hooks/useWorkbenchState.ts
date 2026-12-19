/**
 * Top-level workbench state coordinator composing cohesive hooks cleanly
 * with direct session event subscriptions and pure top-down state flow (`S4-4`).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { WorkbenchTab } from "../api/types";
import { readTabFromLocation } from "../canvas/docHelpers";
import type { SelectedElement } from "../components/canvas/ArchitectureCanvas";
import type { LeftDockPanel } from "../components/canvas/CanvasToolDock";
import { useAiArchitect } from "./useAiArchitect";
import { useCanvasMutations } from "./useCanvasMutations";
import { useConflictResolution, useConflictState } from "./useConflictRecovery";
import { useDocumentActions } from "./useDocumentActions";
import { useMcpInbox } from "./useMcpInbox";
import { useSessionModels } from "./useSessionModels";
import { useTheme } from "./useTheme";
import { useVersionHistory } from "./useVersionHistory";
import { useWorkspaceDocs } from "./useWorkspaceDocs";

export function useWorkbenchState(
  api: LocalCanvasApiPort,
  viewportCenterRef: React.MutableRefObject<(() => { x: number; y: number }) | null>
) {
  const { theme, resolvedTheme, setTheme } = useTheme("system");
  const [activeTab, setActiveTabState] = useState<WorkbenchTab>(() => readTabFromLocation());
  const [selected, setSelected] = useState<SelectedElement | null>(null);
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [bottleneckNodeIds, setBottleneckNodeIds] = useState<ReadonlySet<string>>(new Set());
  const [leftPanel, setLeftPanel] = useState<LeftDockPanel>(null);
  const [showMiniMap, setShowMiniMap] = useState(false);
  const [snapToGrid, setSnapToGrid] = useState(false);
  const [tourOpen, setTourOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [fitSignal, setFitSignal] = useState(0);

  const triggerFit = useCallback(() => setFitSignal((s) => s + 1), []);
  const clearSelection = useCallback(() => setSelected(null), []);
  const selectElement = useCallback((sel: SelectedElement | null) => {
    setSelected(sel);
    if (sel) setInspectorOpen(true);
  }, []);

  const conflictState = useConflictState();
  const { catalog, session, doc, history: docHistory, refreshAll } = useWorkspaceDocs({
    api,
    setBusy,
    triggerFit,
    onClearSelection: clearSelection
  });

  const setActiveTab = useCallback(
    (nextTab: WorkbenchTab, opts?: { skipUrlSync?: boolean; push?: boolean }) => {
      setActiveTabState(nextTab);
      if (opts?.skipUrlSync) return;
      const cur = doc.latestDocRef.current;
      const firstPageId = cur.doc?.pages?.[0]?.id;
      const urlPageId =
        cur.docId && firstPageId && cur.pageId !== firstPageId ? cur.pageId : undefined;
      session.syncLocationHash(cur.docId, urlPageId, {
        tab: nextTab,
        home: nextTab !== "canvas" ? false : undefined,
        push: opts?.push ?? true
      });
    },
    [doc.latestDocRef, session.syncLocationHash]
  );

  useEffect(() => {
    return session.subscribeSessionEvents((ev) => {
      if (ev.type === "hash_change") {
        setActiveTabState(ev.link.tab);
      }
    });
  }, [session.subscribeSessionEvents]);

  const docActions = useDocumentActions({
    api,
    resolvedTheme,
    docState: doc,
    setVersions: docHistory.syncVersions,
    callbacks: {
      refreshAll,
      onSwitchTab: setActiveTab,
      setBusy,
      showInfo: session.showInfo,
      showError: session.showError,
      onRevisionConflict: conflictState.captureConflict
    }
  });

  const syncCatalog = useCallback(
    () => catalog.handleSyncCatalog(() => refreshAll()),
    [catalog.handleSyncCatalog, refreshAll]
  );

  const models = useSessionModels(api, session.showInfo);
  const modelsLoadedRef = useRef(false);
  const setSessionModels = models.setSessionModels;

  useEffect(() => {
    if (leftPanel !== "ai" || modelsLoadedRef.current) return;
    modelsLoadedRef.current = true;
    let cancelled = false;
    void api
      .listSessionModels()
      .then((list) => {
        if (!cancelled) setSessionModels(list);
      })
      .catch(() => {
        modelsLoadedRef.current = false;
      });
    return () => {
      cancelled = true;
    };
  }, [api, leftPanel, setSessionModels]);

  const ai = useAiArchitect({
    api,
    activeDocId: doc.activeDocId,
    selected,
    selectedModelKey: models.selectedModelKey,
    sessionModels: models.sessionModels,
    refreshAll,
    triggerFit,
    setActiveTab,
    setBusy,
    showInfo: session.showInfo,
    showError: session.showError,
    onRevisionConflict: conflictState.captureConflict,
    subscribeSessionEvents: session.subscribeSessionEvents
  });

  const mcpInbox = useMcpInbox({
    api,
    activeDocId: doc.activeDocId,
    activeRevision: doc.revision,
    activePageId: doc.activePageId,
    fallbackLayout: doc.layout,
    busy,
    latestDocRef: doc.latestDocRef,
    deepLinkProposalId: session.deepLinkProposalId,
    onClearDeepLinkProposal: session.clearDeepLinkProposal,
    onDocumentsReconciled: doc.setDocuments,
    refreshAll,
    triggerFit,
    setActiveTab,
    setBusy,
    showInfo: session.showInfo,
    showError: session.showError,
    onClearOtherPreviews: ai.clearProposal,
    onRevisionConflict: conflictState.captureConflict,
    subscribeSessionEvents: session.subscribeSessionEvents
  });

  const mutations = useCanvasMutations({
    api,
    activeDocId: doc.activeDocId,
    selected,
    setSelected,
    latestDocRef: doc.latestDocRef,
    viewportCenterRef,
    enqueueWrite: doc.enqueueWrite,
    commitDocState: doc.commitDocState,
    setDocuments: doc.setDocuments,
    setVersions: docHistory.syncVersions,
    refreshDocLists: doc.refreshDocLists,
    loadDocument: doc.loadDocument,
    setBusy,
    showInfo: session.showInfo,
    showError: session.showError,
    onRevisionConflict: conflictState.captureConflict
  });

  const history = useVersionHistory({
    api,
    historyCursor: docHistory.historyCursor,
    setHistoryCursor: docHistory.setHistoryCursor,
    latestDocRef: doc.latestDocRef,
    enqueueWrite: doc.enqueueWrite,
    commitDocState: doc.commitDocState,
    refreshAll,
    triggerFit,
    setBusy,
    showInfo: session.showInfo,
    showError: session.showError,
    onRevisionConflict: conflictState.captureConflict
  });

  const clearStalePreviews = useCallback(() => {
    ai.clearProposal();
    mcpInbox.clearMcpPreview();
  }, [ai.clearProposal, mcpInbox.clearMcpPreview]);

  const conflictRecovery = useConflictResolution(conflictState, {
    refreshAll,
    clearStalePreviews,
    rerunAiProposal: ai.handleRunAiProposal
  });

  const toggleAiDrawer = useCallback(() => {
    setActiveTab("canvas");
    setLeftPanel((p) => (p === "ai" ? null : "ai"));
  }, [setActiveTab]);
  const openAiGenerate = useCallback(() => {
    setActiveTab("canvas");
    ai.setAiMode("generate");
    setLeftPanel("ai");
  }, [ai, setActiveTab]);
  const sendFindingToAi = useCallback(
    (prompt: string, affectedIds: string[]) => {
      if (affectedIds.length) setBottleneckNodeIds(new Set(affectedIds));
      setActiveTab("canvas");
      ai.prefillPatchPrompt(prompt);
      setLeftPanel("ai");
    },
    [ai, setActiveTab]
  );

  const previewOverlay = ai.isVisualPreview
    ? {
        active: true,
        summary: ai.proposal?.diff?.patch_summary ?? ai.proposal?.diff?.summary,
        busy,
        onApprove: ai.canCommitProposal ? () => void ai.handleApproveCommit() : undefined,
        onDiscard: ai.clearProposal
      }
    : undefined;

  return {
    theme,
    resolvedTheme,
    setTheme,
    activeTab,
    setActiveTab,
    selected,
    setSelected: selectElement,
    clearSelection,
    inspectorOpen,
    setInspectorOpen,
    bottleneckNodeIds,
    setBottleneckNodeIds,
    leftPanel,
    setLeftPanel,
    showMiniMap,
    setShowMiniMap,
    snapToGrid,
    setSnapToGrid,
    tourOpen,
    setTourOpen,
    busy,
    setBusy,
    fitSignal,
    triggerFit,
    catalog,
    session,
    doc,
    docHistory,
    docActions,
    refreshAll,
    syncCatalog,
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
  };
}
