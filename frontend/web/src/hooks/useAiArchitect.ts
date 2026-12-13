/**
 * AI Architect proposal workflow hook: SSE progress feed, propose/generate,
 * visual diff preview sets, approve/commit, and discard (`AGENTS.md` §7).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { AiApiPort } from "../api/client";
import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  ChatEntry,
  DistillSpecRequest,
  DistillSpecResponse,
  LongSpecMode,
  SessionModelProfile,
  WorkbenchTab
} from "../api/types";
import type { PreviewDiffSets } from "../canvas/layoutAdapter";
import type { SelectedElement } from "./useCanvasMutations";
import type { CaptureConflictFn } from "./useConflictRecovery";

export type AiMode = "ask" | "patch" | "generate";

export interface RunAiProposalInput {
  mode: AiMode;
  prompt: string;
  provider: string;
  model?: string;
  modelProfileId?: string;
  pageId?: string | null;
  title?: string;
  specMode?: LongSpecMode;
  maxPages?: number;
  requestId?: string;
  image?: AiImageAttachment | null;
}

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
}

let aiActionsCache: typeof import("./aiArchitectActions") | null = null;
const loadAiActions = () =>
  aiActionsCache ? Promise.resolve(aiActionsCache) : import("./aiArchitectActions").then((m) => (aiActionsCache = m));

export function useAiArchitect({
  api, activeDocId, selected, selectedModelKey, sessionModels,
  refreshAll, triggerFit, setActiveTab, setBusy, showInfo, showError, onRevisionConflict
}: UseAiArchitectOptions) {
  const [aiMode, setAiMode] = useState<AiMode>("patch");
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
  const [proposalDiffSets, setProposalDiffSets] = useState<PreviewDiffSets | undefined>(undefined);
  const [activePreviewPageId, setActivePreviewPageId] = useState("");
  const [visualPreviewActive, setVisualPreviewActive] = useState(false);
  const [aiProgressEvents, setAiProgressEvents] = useState<AiProgressEvent[]>([]);
  const [chatHistory, setChatHistory] = useState<ChatEntry[]>([]);
  const [prefillPrompt, setPrefillPrompt] = useState<{ nonce: number; text: string } | null>(null);
  const aiRequestIdRef = useRef<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  const lastRunInputRef = useRef<{ input: RunAiProposalInput; imageLost: boolean } | null>(null);
  const prefillNonceRef = useRef(0);

  const prefillPatchPrompt = useCallback((text: string) => {
    setAiMode("patch");
    prefillNonceRef.current += 1;
    setPrefillPrompt({ nonce: prefillNonceRef.current, text });
  }, []);
  const clearPrefillPrompt = useCallback(() => setPrefillPrompt(null), []);

  useEffect(() => () => abortRef.current?.abort(), []);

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
        if (!rows?.length) {
          setChatHistory([]);
          return;
        }
        const { mapChatRowsToEntries } = await loadAiActions();
        if (!cancelled) setChatHistory(mapChatRowsToEntries(rows));
      })
      .catch(() => {
        if (!cancelled) setChatHistory([]);
      });
    return () => {
      cancelled = true;
    };
  }, [api, activeDocId]);

  const appendChatEntry = useCallback((entry: ChatEntry) => {
    setChatHistory((prev) => (prev.some((c) => c.id === entry.id) ? prev : [...prev, entry]));
  }, []);

  const clearHistory = useCallback(async () => {
    setChatHistory([]);
    if (!activeDocId || typeof api.clearChatMessages !== "function") return;
    try {
      await api.clearChatMessages(activeDocId);
    } catch (err) {
      showError(err);
    }
  }, [api, activeDocId, showError]);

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

  const handleDistillSpec = useCallback(
    async (req: DistillSpecRequest, signal?: AbortSignal): Promise<DistillSpecResponse> =>
      (aiActionsCache ?? (await loadAiActions())).execDistillSpec(api, req, signal),
    [api]
  );

  const handleSseAiProgress = useCallback((ev: AiProgressEvent) => {
    const activeReq = aiRequestIdRef.current;
    if (!activeReq || !ev.request_id || ev.request_id === activeReq) {
      setAiProgressEvents((prev) => [...prev.slice(-19), ev]);
    }
  }, []);

  const handleRunAiProposal = useCallback(
    async (opts: RunAiProposalInput) => {
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;
      const reqId = opts.requestId || `web-ai-${Date.now()}`;
      aiRequestIdRef.current = reqId;
      setAiProgressEvents([]);
      setBusy(true);
      try {
        const { execRunAiProposal } = aiActionsCache ?? (await loadAiActions());
        await execRunAiProposal({
          api, activeDocId, selected, selectedModelKey, sessionModels, opts, reqId,
          controller,
          isCurrentController: () => abortRef.current === controller,
          onClearReqId: () => { aiRequestIdRef.current = null; },
          onFinish: () => { abortRef.current = null; setBusy(false); },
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
          setBusy(false);
        }
        showError(err);
      }
    },
    [api, activeDocId, selected, selectedModelKey, sessionModels, appendChatEntry, triggerFit, setBusy, showInfo, showError]
  );

  const handleApproveCommit = useCallback(async () => {
    if (!proposal) return;
    setBusy(true);
    try {
      const { execApproveAiCommit } = aiActionsCache ?? (await loadAiActions());
      await execApproveAiCommit({
        api, activeDocId, proposal, lastRunInput: lastRunInputRef.current,
        clearProposal, refreshAll, setChatHistory, setActiveTab,
        showInfo, showError, onRevisionConflict
      });
    } finally {
      setBusy(false);
    }
  }, [api, activeDocId, proposal, clearProposal, refreshAll, setActiveTab, setBusy, showInfo, showError, onRevisionConflict]);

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

  return {
    aiMode, setAiMode, proposal, activePreviewPageId, setActivePreviewPageId,
    visualPreviewActive, setVisualPreviewActive, aiProgressEvents, chatHistory,
    appendChatEntry, clearHistory, handleSseAiProgress, clearProposal, cancelActiveRequest,
    handleRunAiProposal, handleDistillSpec, handleApproveCommit, previewLayout, isVisualPreview,
    canCommitProposal, previewDiff, prefillPrompt, prefillPatchPrompt, clearPrefillPrompt
  };
}
