/**
 * AI Architect proposal workflow hook: SSE progress feed, propose/generate,
 * visual diff preview sets, approve/commit, and discard (`AGENTS.md` §7).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { AiApiPort } from "../../api/client";
import type {
  AiDeltaEvent,
  AiProgressEvent,
  AiProposalDto,
  ChatEntry,
  DistillSpecRequest,
  DistillSpecResponse,
  SessionModelProfile,
  WorkbenchTab
} from "../../api/types";
import type { PreviewDiffSets } from "../../canvas/layoutAdapter";
import type {
  AiMode,
  CaptureConflictFn,
  RunAiProposalInput,
  SelectedElement
} from "../../canvas/canvasStateTypes";
import type { WorkspaceSessionListener } from "../document/useWorkspaceSession";

export type { AiMode, RunAiProposalInput };

export interface UseAiArchitectOptions {
  api: AiApiPort;
  activeDocId: string;
  selected: SelectedElement | null;
  selectedModelKey: string;
  sessionModels: SessionModelProfile[];
  refreshAll: (preferredDocId?: string) => Promise<void>;
  triggerFit: () => void;
  setActiveTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
  onCommitted?: () => void;
  subscribeSessionEvents?: (listener: WorkspaceSessionListener) => () => void;
}

let aiActionsCache: typeof import("../actions/aiArchitectActions") | null = null;
const loadAiActions = () =>
  aiActionsCache ? Promise.resolve(aiActionsCache) : import("../actions/aiArchitectActions").then((m) => (aiActionsCache = m));

export function useAiArchitect({
  api, activeDocId, selected, selectedModelKey, sessionModels,
  refreshAll, triggerFit, setActiveTab, setBusy, showInfo, showError, onRevisionConflict, onCommitted, subscribeSessionEvents
}: UseAiArchitectOptions) {
  const [aiMode, setAiMode] = useState<AiMode>("patch");
  const [aiBusy, setAiBusy] = useState(false);
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
  const [proposalDiffSets, setProposalDiffSets] = useState<PreviewDiffSets | undefined>(undefined);
  const [activePreviewPageId, setActivePreviewPageId] = useState("");
  const [visualPreviewActive, setVisualPreviewActive] = useState(false);
  const [aiProgressEvents, setAiProgressEvents] = useState<AiProgressEvent[]>([]);
  const [askBusy, setAskBusy] = useState(false);
  const [askProgressEvents, setAskProgressEvents] = useState<AiProgressEvent[]>([]);
  const [chatHistory, setChatHistory] = useState<ChatEntry[]>([]);
  const chatHistoryRef = useRef<ChatEntry[]>([]);
  chatHistoryRef.current = chatHistory;
  const [prefillPrompt, setPrefillPrompt] = useState<{ nonce: number; text: string } | null>(null);
  const aiRequestIdRef = useRef<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const askRequestIdRef = useRef<string | null>(null);
  const askAbortRef = useRef<AbortController | null>(null);
  const lastRunInputRef = useRef<{ input: RunAiProposalInput; imageLost: boolean } | null>(null);
  const prefillNonceRef = useRef(0);

  const prefillPatchPrompt = useCallback((text: string) => {
    setAiMode("patch");
    prefillNonceRef.current += 1;
    setPrefillPrompt({ nonce: prefillNonceRef.current, text });
  }, []);
  const clearPrefillPrompt = useCallback(() => setPrefillPrompt(null), []);

  useEffect(() => () => { abortRef.current?.abort(); askAbortRef.current?.abort(); }, []);

  useEffect(() => {
    let cancelled = false;
    if (!activeDocId || typeof api.listChatMessages !== "function") {
      setChatHistory([]);
      return;
    }
    api
      .listChatMessages(activeDocId)
      .then(async (rows) => {
        if (cancelled) return;
        setChatHistory(rows?.length ? (await loadAiActions()).mapChatRowsToEntries(rows) : []);
      })
      .catch(() => {
        if (!cancelled) setChatHistory([]);
      });
    return () => {
      cancelled = true;
    };
  }, [api, activeDocId]);

  const appendChatEntry = useCallback((entry: ChatEntry) => {
    setChatHistory((prev) => {
      const idx = prev.findIndex((c) => c.id === entry.id);
      if (idx === -1) return [...prev, entry];
      const next = [...prev];
      next[idx] = { ...prev[idx], ...entry };
      return next;
    });
  }, []);

  const clearChatBy = useCallback(async (mode: "all" | "build" | "ask") => {
    const remaining = mode === "all" ? [] : chatHistoryRef.current.filter((c) => (mode === "build" ? c.mode === "ask" : c.mode !== "ask"));
    chatHistoryRef.current = remaining;
    setChatHistory(remaining);
    if (remaining.length === 0 && activeDocId && typeof api.clearChatMessages === "function") {
      try { await api.clearChatMessages(activeDocId); } catch (err) { showError(err); }
    }
  }, [api, activeDocId, showError]);
  const clearHistory = useCallback(() => clearChatBy("all"), [clearChatBy]);
  const clearBuildHistory = useCallback(() => clearChatBy("build"), [clearChatBy]);
  const clearAskHistory = useCallback(() => clearChatBy("ask"), [clearChatBy]);

  const clearProposal = useCallback(() => {
    setProposal(null);
    setProposalDiffSets(undefined);
    setActivePreviewPageId("");
    setVisualPreviewActive(false);
    setAiProgressEvents([]);
    aiRequestIdRef.current = null;
    lastRunInputRef.current = null;
  }, []);

  const cancelActiveRequest = useCallback(() => {
    abortRef.current?.abort();
  }, []);

  const cancelAskRequest = useCallback(() => {
    askAbortRef.current?.abort();
  }, []);

  const handleDistillSpec = useCallback(
    async (req: DistillSpecRequest, signal?: AbortSignal): Promise<DistillSpecResponse> =>
      (aiActionsCache ?? (await loadAiActions())).execDistillSpec(api, req, signal),
    [api]
  );

  const handleSseAiProgress = useCallback((ev: AiProgressEvent) => {
    const activeAskReq = askRequestIdRef.current;
    if (activeAskReq && ev.request_id === activeAskReq) {
      setAskProgressEvents((prev) => [...prev.slice(-19), ev]);
      return;
    }
    const activeReq = aiRequestIdRef.current;
    if (!activeReq || !ev.request_id || ev.request_id === activeReq) {
      setAiProgressEvents((prev) => [...prev.slice(-19), ev]);
    }
  }, []);

  const handleSseAiDelta = useCallback((ev: AiDeltaEvent) => {
    const activeReq = askRequestIdRef.current ?? aiRequestIdRef.current;
    if (!ev.request_id || (activeReq && ev.request_id !== activeReq)) return;
    const entryId = `a-${ev.request_id}`;
    setChatHistory((prev) => {
      const idx = prev.findIndex((c) => c.id === entryId);
      if (idx === -1) {
        if (!ev.delta) return prev;
        return [...prev, { id: entryId, role: "assistant", mode: "ask", text: ev.delta, streaming: !ev.done }];
      }
      const cur = prev[idx];
      const next = [...prev];
      next[idx] = {
        ...cur,
        text: `${cur.text}${ev.delta ?? ""}`,
        streaming: ev.done ? false : cur.streaming ?? true
      };
      return next;
    });
  }, []);

  useEffect(() => {
    if (!subscribeSessionEvents) return undefined;
    return subscribeSessionEvents((ev) => {
      if (ev.type === "doc_loading") {
        clearProposal();
      } else if (ev.type === "sse") {
        if (ev.envelope.event === "ai_progress") {
          handleSseAiProgress(ev.envelope.data as unknown as AiProgressEvent);
        } else if (ev.envelope.event === "ai_delta") {
          handleSseAiDelta(ev.envelope.data as unknown as AiDeltaEvent);
        }
      }
    });
  }, [subscribeSessionEvents, clearProposal, handleSseAiProgress, handleSseAiDelta]);

  const handleRunAiProposal = useCallback(
    async (opts: RunAiProposalInput): Promise<boolean> => {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;
      const reqId = opts.requestId || `web-${opts.mode === "ask" ? "ask" : "ai"}-${Date.now()}`;
      aiRequestIdRef.current = reqId;
      setAiProgressEvents([]);
      setAiBusy(true);
      try {
        const { execRunAiProposal } = aiActionsCache ?? (await loadAiActions());
        return await execRunAiProposal({
          api, activeDocId, selected, selectedModelKey, sessionModels, opts, reqId,
          controller,
          isCurrentController: () => abortRef.current === controller,
          onClearReqId: () => { aiRequestIdRef.current = null; },
          onFinish: () => { abortRef.current = null; setAiBusy(false); },
          setLastRunInput: (val) => { lastRunInputRef.current = val; },
          appendChatEntry,
          onProposalReady: (res, firstPageId, hasPreview, diffSets) => {
            setProposal(res);
            setProposalDiffSets(diffSets);
            setActivePreviewPageId(firstPageId);
            setVisualPreviewActive(hasPreview);
          },
          triggerFit, showInfo, showError
        });
      } catch (err) {
        if (abortRef.current === controller) {
          abortRef.current = null;
          setAiBusy(false);
        }
        showError(err);
        return false;
      }
    },
    [api, activeDocId, selected, selectedModelKey, sessionModels, appendChatEntry, triggerFit, showInfo, showError]
  );

  const handleAskQuestion = useCallback(
    async (opts: RunAiProposalInput): Promise<boolean> => {
      askAbortRef.current?.abort();
      const controller = new AbortController();
      askAbortRef.current = controller;
      const reqId = opts.requestId || `web-ask-${Date.now()}`;
      askRequestIdRef.current = reqId;
      setAskProgressEvents([]);
      setAskBusy(true);
      appendChatEntry({
        id: `u-${reqId}`, role: "user", mode: "ask", provider: opts.provider,
        text: opts.prompt.length > 240 ? `${opts.prompt.slice(0, 220)}... (${opts.prompt.length} chars)` : opts.prompt
      });
      try {
        const { execRunAiProposal } = aiActionsCache ?? (await loadAiActions());
        return await execRunAiProposal({
          api, activeDocId, selected, selectedModelKey, sessionModels,
          opts: { ...opts, mode: "ask", requestId: reqId }, reqId,
          controller,
          isCurrentController: () => askAbortRef.current === controller,
          onClearReqId: () => { askRequestIdRef.current = null; },
          onFinish: () => { askAbortRef.current = null; askRequestIdRef.current = null; setAskBusy(false); },
          setLastRunInput: () => undefined,
          appendChatEntry,
          onProposalReady: () => undefined,
          triggerFit, showInfo, showError
        });
      } catch (err) {
        if (askAbortRef.current === controller) {
          askAbortRef.current = null;
          askRequestIdRef.current = null;
          setAskBusy(false);
        }
        showError(err);
        return false;
      }
    },
    [api, activeDocId, selected, selectedModelKey, sessionModels, appendChatEntry, triggerFit, showInfo, showError]
  );

  const handleApproveCommit = useCallback(async () => {
    if (!proposal) return;
    setBusy(true);
    try {
      const { execApproveAiCommit } = aiActionsCache ?? (await loadAiActions());
      await execApproveAiCommit({
        api, activeDocId, proposal, lastRunInput: lastRunInputRef.current,
        clearProposal, onCommitted, refreshAll, setChatHistory, setActiveTab,
        showInfo, showError, onRevisionConflict
      });
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, proposal, clearProposal, onCommitted, refreshAll, setActiveTab, setBusy, showInfo, showError, onRevisionConflict]);

  const pageLayouts = proposal?.page_layouts ?? [];
  const previewLayout =
    (activePreviewPageId ? pageLayouts.find((l) => l.page_id === activePreviewPageId) : undefined) ??
    pageLayouts[0] ??
    proposal?.preview_layout ??
    proposal?.layout_preview ??
    null;
  const isVisualPreview = Boolean(proposal && visualPreviewActive && previewLayout && proposal.proposed_document);
  const canCommitProposal =
    proposal !== null && (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");
  const previewDiff = isVisualPreview ? proposalDiffSets : undefined;
  const buildChatHistory = chatHistory.filter((c) => c.mode !== "ask");
  const askChatHistory = chatHistory.filter((c) => c.mode === "ask");

  return {
    aiMode, setAiMode, aiBusy, askBusy, proposal, activePreviewPageId, setActivePreviewPageId,
    visualPreviewActive, setVisualPreviewActive, aiProgressEvents, askProgressEvents,
    chatHistory, buildChatHistory, askChatHistory,
    appendChatEntry, clearHistory, clearBuildHistory, clearAskHistory,
    handleSseAiProgress, handleSseAiDelta, clearProposal, cancelActiveRequest, cancelAskRequest,
    handleRunAiProposal, handleAskQuestion, handleDistillSpec, handleApproveCommit, previewLayout, isVisualPreview,
    canCommitProposal, previewDiff, prefillPrompt, prefillPatchPrompt, clearPrefillPrompt
  };
}
