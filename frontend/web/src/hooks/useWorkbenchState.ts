import { useCallback, useEffect, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { AiDeltaEvent, AiProgressEvent, SseEnvelope, WorkbenchTab } from "../api/types";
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
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [bottleneckNodeIds, setBottleneckNodeIds] = useState<ReadonlySet<string>>(new Set());
  const [leftPanel, setLeftPanel] = useState<LeftDockPanel>(null);
  const [showMiniMap, setShowMiniMap] = useState(false);
  const [snapToGrid, setSnapToGrid] = useState(false);

  const clearSelection = useCallback(() => setSelected(null), []);
  const selectElement = useCallback((sel: SelectedElement | null) => {
    setSelected(sel);
    if (sel) setInspectorOpen(true);
  }, []);
  const cbRef = useRef<{
    clearProposal: () => void;
    clearMcpPreview: () => void;
    aiProgress: (ev: AiProgressEvent) => void;
    aiDelta: (ev: AiDeltaEvent) => void;
    sseEvent: (ev: SseEnvelope) => void;
    sseStatus: (ok: boolean) => void;
    captureConflict: CaptureConflictFn;
  }>({
    clearProposal: () => undefined,
    clearMcpPreview: () => undefined,
    aiProgress: () => undefined,
    aiDelta: () => undefined,
    sseEvent: () => undefined,
    sseStatus: () => undefined,
    captureConflict: () => false
  });
  const onRevisionConflict = useCallback<CaptureConflictFn>(
    (err, ctx) => cbRef.current.captureConflict(err, ctx),
    []
  );

  const ws = useWorkspaceDocs({
    api,
    resolvedTheme,
    onAiProgressEvent: useCallback((ev: AiProgressEvent) => cbRef.current.aiProgress(ev), []),
    onAiDeltaEvent: useCallback((ev: AiDeltaEvent) => cbRef.current.aiDelta(ev), []),
    onSseEvent: useCallback((ev: SseEnvelope) => cbRef.current.sseEvent(ev), []),
    onSseStatusChange: useCallback((ok: boolean) => cbRef.current.sseStatus(ok), []),
    onClearProposal: useCallback(() => cbRef.current.clearProposal(), []),
    onClearSelection: clearSelection,
    onSwitchTab: setActiveTab,
    onRevisionConflict
  });

  const models = useSessionModels(api, ws.showInfo);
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
    activeDocId: ws.activeDocId,
    selected,
    selectedModelKey: models.selectedModelKey,
    sessionModels: models.sessionModels,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setActiveTab,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onRevisionConflict
  });
  cbRef.current.clearProposal = ai.clearProposal;
  cbRef.current.aiProgress = ai.handleSseAiProgress;
  cbRef.current.aiDelta = ai.handleSseAiDelta;

  const mcpInbox = useMcpInbox({
    api,
    activeDocId: ws.activeDocId,
    activeRevision: ws.revision,
    activePageId: ws.activePageId,
    fallbackLayout: ws.layout,
    busy: ws.busy,
    latestDocRef: ws.latestDocRef,
    deepLinkProposalId: ws.deepLinkProposalId,
    onClearDeepLinkProposal: ws.clearDeepLinkProposal,
    onDocumentsReconciled: ws.setDocuments,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setActiveTab,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onClearOtherPreviews: ai.clearProposal,
    onRevisionConflict
  });
  cbRef.current.clearMcpPreview = mcpInbox.clearMcpPreview;
  cbRef.current.sseEvent = mcpInbox.handleSseEvent;
  cbRef.current.sseStatus = mcpInbox.handleSseStatusChange;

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
    historyCursor: ws.historyCursor,
    setHistoryCursor: ws.setHistoryCursor,
    latestDocRef: ws.latestDocRef,
    enqueueWrite: ws.enqueueWrite,
    commitDocState: ws.commitDocState,
    refreshAll: ws.refreshAll,
    triggerFit: ws.triggerFit,
    setBusy: ws.setBusy,
    showInfo: ws.showInfo,
    showError: ws.showError,
    onRevisionConflict
  });

  const clearStalePreviews = useCallback(() => { cbRef.current.clearProposal(); cbRef.current.clearMcpPreview(); }, []);
  const conflictRecovery = useConflictRecovery({ refreshAll: ws.refreshAll, clearStalePreviews, rerunAiProposal: ai.handleRunAiProposal });
  cbRef.current.captureConflict = conflictRecovery.captureConflict;

  const toggleAiDrawer = useCallback(() => { setActiveTab("canvas"); setLeftPanel((p) => (p === "ai" ? null : "ai")); }, []);
  const openAiGenerate = useCallback(() => { setActiveTab("canvas"); ai.setAiMode("generate"); setLeftPanel("ai"); }, [ai]);
  const sendFindingToAi = useCallback((prompt: string, affectedIds: string[]) => {
    if (affectedIds.length) setBottleneckNodeIds(new Set(affectedIds));
    setActiveTab("canvas"); ai.prefillPatchPrompt(prompt); setLeftPanel("ai");
  }, [ai]);

  const previewOverlay = ai.isVisualPreview ? {
    active: true,
    summary: ai.proposal?.diff?.patch_summary ?? ai.proposal?.diff?.summary,
    busy: ws.busy,
    onApprove: ai.canCommitProposal ? () => void ai.handleApproveCommit() : undefined,
    onDiscard: ai.clearProposal
  } : undefined;

  return {
    theme, resolvedTheme, setTheme, activeTab, setActiveTab, selected, setSelected: selectElement, clearSelection,
    inspectorOpen, setInspectorOpen,
    bottleneckNodeIds, setBottleneckNodeIds, leftPanel, setLeftPanel, showMiniMap, setShowMiniMap,
    snapToGrid, setSnapToGrid, ws, models, ai, mcpInbox, mutations, history, conflictRecovery,
    toggleAiDrawer, openAiGenerate, sendFindingToAi, previewOverlay
  };
}
