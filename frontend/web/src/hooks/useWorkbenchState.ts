import { useCallback, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { AiProgressEvent, SessionModelProfile, SseEnvelope, WorkbenchTab } from "../api/types";
import type { SelectedElement } from "../components/canvas/ArchitectureCanvas";
import type { LeftDockPanel } from "../components/canvas/CanvasToolDock";
import { useAiArchitect } from "./useAiArchitect";
import { useCanvasMutations } from "./useCanvasMutations";
import { useConflictRecovery, type CaptureConflictFn } from "./useConflictRecovery";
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
  const [activeTab, setActiveTab] = useState<WorkbenchTab>("canvas");
  const [selected, setSelected] = useState<SelectedElement | null>(null);
  const [bottleneckNodeIds, setBottleneckNodeIds] = useState<ReadonlySet<string>>(new Set());
  const [leftPanel, setLeftPanel] = useState<LeftDockPanel>(null);
  const [showMiniMap, setShowMiniMap] = useState(false);
  const [snapToGrid, setSnapToGrid] = useState(false);

  const clearSelection = useCallback(() => setSelected(null), []);
  const clearProposalRef = useRef<() => void>(() => undefined);
  const clearMcpPreviewRef = useRef<() => void>(() => undefined);
  const aiProgressRef = useRef<(ev: AiProgressEvent) => void>(() => undefined);
  const sseEventRef = useRef<(ev: SseEnvelope) => void>(() => undefined);
  const sseStatusRef = useRef<(ok: boolean) => void>(() => undefined);
  const setModelsRef = useRef<(m: SessionModelProfile[]) => void>(() => undefined);
  const captureConflictRef = useRef<CaptureConflictFn>(() => false);
  const onRevisionConflict = useCallback<CaptureConflictFn>(
    (err, ctx) => captureConflictRef.current(err, ctx),
    []
  );

  const ws = useWorkspaceDocs({
    api,
    resolvedTheme,
    onSessionModelsLoaded: useCallback((m: SessionModelProfile[]) => setModelsRef.current(m), []),
    onAiProgressEvent: useCallback((ev: AiProgressEvent) => aiProgressRef.current(ev), []),
    onSseEvent: useCallback((ev: SseEnvelope) => sseEventRef.current(ev), []),
    onSseStatusChange: useCallback((ok: boolean) => sseStatusRef.current(ok), []),
    onClearProposal: useCallback(() => clearProposalRef.current(), []),
    onClearSelection: clearSelection,
    onSwitchTab: setActiveTab,
    onRevisionConflict
  });

  const models = useSessionModels(api, ws.showInfo);
  setModelsRef.current = models.setSessionModels;

  const ai = useAiArchitect({
    api,
    activeDocId: ws.activeDocId,
    selected,
    selectedModelKey: models.selectedModelKey,
    sessionModels: models.sessionModels,
    setRedoStack: ws.setRedoStack,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setActiveTab,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onRevisionConflict
  });
  clearProposalRef.current = ai.clearProposal;
  aiProgressRef.current = ai.handleSseAiProgress;

  const mcpInbox = useMcpInbox({
    api,
    activeDocId: ws.activeDocId,
    activeRevision: ws.revision,
    activePageId: ws.activePageId,
    fallbackLayout: ws.layout,
    busy: ws.busy,
    latestDocRef: ws.latestDocRef,
    setRedoStack: ws.setRedoStack,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setActiveTab,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onClearOtherPreviews: ai.clearProposal,
    onRevisionConflict
  });
  clearMcpPreviewRef.current = mcpInbox.clearMcpPreview;
  sseEventRef.current = mcpInbox.handleSseEvent;
  sseStatusRef.current = mcpInbox.handleSseStatusChange;

  const mutations = useCanvasMutations({
    api,
    activeDocId: ws.activeDocId,
    selected,
    setSelected,
    latestDocRef: ws.latestDocRef,
    viewportCenterRef,
    enqueueWrite: ws.enqueueWrite,
    commitDocState: ws.commitDocState,
    setDocuments: ws.setDocuments,
    setVersions: ws.setVersions,
    refreshDocLists: ws.refreshDocLists,
    loadDocument: ws.loadDocument,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onRevisionConflict
  });

  const history = useVersionHistory({
    api,
    versions: ws.versions,
    redoStack: ws.redoStack,
    setRedoStack: ws.setRedoStack,
    latestDocRef: ws.latestDocRef,
    enqueueWrite: ws.enqueueWrite,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onRevisionConflict
  });

  const clearStalePreviews = useCallback(() => {
    clearProposalRef.current();
    clearMcpPreviewRef.current();
  }, []);

  const conflictRecovery = useConflictRecovery({
    refreshAll: ws.refreshAll,
    clearStalePreviews,
    rerunAiProposal: ai.handleRunAiProposal
  });
  captureConflictRef.current = conflictRecovery.captureConflict;

  const toggleAiDrawer = useCallback(() => {
    setActiveTab("canvas");
    setLeftPanel((prev) => (prev === "ai" ? null : "ai"));
  }, []);

  const openAiGenerate = useCallback(() => {
    setActiveTab("canvas");
    ai.setAiMode("generate");
    setLeftPanel("ai");
  }, [ai]);

  const sendFindingToAi = useCallback(
    (prompt: string, affectedIds: string[]) => {
      if (affectedIds.length > 0) setBottleneckNodeIds(new Set(affectedIds));
      setActiveTab("canvas");
      ai.prefillPatchPrompt(prompt);
      setLeftPanel("ai");
    },
    [ai]
  );

  const previewOverlay = ai.isVisualPreview
    ? {
        active: true,
        summary: ai.proposal?.diff?.patch_summary ?? ai.proposal?.diff?.summary,
        busy: ws.busy,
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
  };
}
