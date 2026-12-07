/**
 * AI Architect proposal workflow hook: SSE progress feed, propose/generate,
 * visual diff preview sets, approve/commit, and discard (`AGENTS.md` §7).
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { ApiClientError, isAlreadyDecidedProposalError, type AiApiPort } from "../api/client";
import type {
  AiImageAttachment,
  AiProgressEvent,
  AiProposalDto,
  ChatEntry,
  ChatMessageDto,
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
  setRedoStack: React.Dispatch<React.SetStateAction<string[]>>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  triggerFit: () => void;
  setActiveTab: (tab: WorkbenchTab) => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}

export function useAiArchitect({
  api,
  activeDocId,
  selected,
  selectedModelKey,
  sessionModels,
  setRedoStack,
  refreshAll,
  triggerFit,
  setActiveTab,
  setBusy,
  showInfo,
  showError,
  onRevisionConflict
}: UseAiArchitectOptions) {
  const [aiMode, setAiMode] = useState<AiMode>("patch");
  const [proposal, setProposal] = useState<AiProposalDto | null>(null);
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

  const mapRowsToEntries = useCallback(
    (rows: ChatMessageDto[]): ChatEntry[] =>
      rows.map((m) => ({
        id: m.message_id,
        role: m.role === "assistant" ? "assistant" : "user",
        provider: m.model_id ?? undefined,
        text: m.content_redacted
      })),
    []
  );

  useEffect(() => {
    let cancelled = false;
    if (!activeDocId || typeof api.listChatMessages !== "function") {
      setChatHistory([]);
      return;
    }
    api
      .listChatMessages(activeDocId)
      .then((rows) => {
        if (!cancelled) setChatHistory(mapRowsToEntries(rows ?? []));
      })
      .catch(() => {
        if (!cancelled) setChatHistory([]);
      });
    return () => {
      cancelled = true;
    };
  }, [api, activeDocId, mapRowsToEntries]);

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
    setActivePreviewPageId("");
    setVisualPreviewActive(false);
    setAiProgressEvents([]);
    aiRequestIdRef.current = null;
    lastRunInputRef.current = null;
  }, []);

  const cancelActiveRequest = useCallback(() => {
    abortRef.current?.abort();
  }, []);

  const handleSseAiProgress = useCallback((ev: AiProgressEvent) => {
    const activeReq = aiRequestIdRef.current;
    if (!activeReq || !ev.request_id || ev.request_id === activeReq) {
      setAiProgressEvents((prev) => [...prev.slice(-19), ev]);
    }
  }, []);

  const handleRunAiProposal = useCallback(
    async (opts: RunAiProposalInput) => {
      if (opts.mode === "ask" && !activeDocId) {
        showError(
          new ApiClientError(
            400,
            "ACTIVE_DOC_REQUIRED",
            "Open or generate a document before asking AI questions."
          )
        );
        return;
      }
      abortRef.current?.abort();
      const controller = new AbortController();
      abortRef.current = controller;

      const reqId = opts.requestId || `web-ai-${Date.now()}`;
      aiRequestIdRef.current = reqId;
      setAiProgressEvents([]);
      setBusy(true);
      try {
        let resolvedProvider = opts.provider;
        let resolvedModel = opts.model;
        let resolvedProfileId = opts.modelProfileId;
        if (!resolvedProfileId && selectedModelKey.startsWith("profile:")) {
          const profileId = selectedModelKey.slice("profile:".length);
          const profile = sessionModels.find((m) => m.id === profileId);
          if (profile) {
            resolvedProvider = profile.protocol;
            resolvedModel = profile.model_id;
            resolvedProfileId = profile.id;
          }
        }
        const selection =
          (opts.mode === "patch" || opts.mode === "ask") && selected && selected.type !== "edge"
            ? selected.type === "node"
              ? { selected_nodes: [selected.id] }
              : { selected_containers: [selected.id] }
            : undefined;
        const assertActive = () => {
          if (controller.signal.aborted || abortRef.current !== controller) {
            throw new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user");
          }
        };
        if (opts.mode === "ask") {
          const askRes = await api.askAiQuestion(activeDocId, opts.prompt, {
            pageId: opts.pageId,
            selection,
            provider: resolvedProvider,
            model: resolvedModel,
            model_profile_id: resolvedProfileId,
            requestId: reqId,
            signal: controller.signal
          });
          assertActive();
          appendChatEntry({
            id: `a-${reqId}`,
            role: "assistant",
            mode: "ask",
            provider: askRes.model_id || askRes.provider_id,
            text: askRes.answer_markdown,
            ok: true
          });
          return;
        }
        const hasValidImg = Boolean(opts.image?.mime_type && opts.image?.base64_data);
        lastRunInputRef.current = {
          imageLost: Boolean(opts.image && !hasValidImg),
          input: {
            mode: opts.mode,
            prompt: opts.prompt,
            provider: resolvedProvider,
            ...(resolvedModel !== undefined ? { model: resolvedModel } : {}),
            ...(resolvedProfileId !== undefined ? { modelProfileId: resolvedProfileId } : {}),
            ...(opts.pageId !== undefined ? { pageId: opts.pageId } : {}),
            ...(opts.title !== undefined ? { title: opts.title } : {}),
            ...(opts.specMode !== undefined ? { specMode: opts.specMode } : {}),
            ...(opts.maxPages !== undefined ? { maxPages: opts.maxPages } : {}),
            image: hasValidImg
              ? { mime_type: opts.image!.mime_type, base64_data: opts.image!.base64_data }
              : null
          }
        };
        const res =
          opts.mode === "generate" || !activeDocId
            ? await api.generateAiArchitecture(opts.prompt, {
                provider: resolvedProvider,
                model: resolvedModel,
                model_profile_id: resolvedProfileId,
                documentTitle: opts.title,
                specMode: opts.specMode,
                maxPages: opts.maxPages,
                requestId: reqId,
                image: opts.image ?? null,
                signal: controller.signal
              })
            : await api.proposeAiEdit(activeDocId, opts.prompt, resolvedProvider, resolvedModel, {
                requestId: reqId,
                selection,
                image: opts.image ?? null,
                model_profile_id: resolvedProfileId,
                signal: controller.signal
              });
        assertActive();
        const firstPreviewLayout = res.page_layouts?.[0] ?? res.preview_layout ?? res.layout_preview;
        const hasPreview = Boolean(firstPreviewLayout && res.proposed_document);
        setProposal(res);
        setActivePreviewPageId(
          firstPreviewLayout?.page_id ?? res.proposed_document?.pages?.[0]?.id ?? ""
        );
        setVisualPreviewActive(hasPreview);
        if (hasPreview) triggerFit();
        showInfo(`Proposal "${res.proposal_id}" ready (${res.status}).`);
      } catch (err) {
        if (abortRef.current !== controller) return;
        const isCancelled =
          (err instanceof ApiClientError && err.code === "REQUEST_CANCELLED") ||
          (typeof err === "object" && err !== null && "code" in err && (err as { code?: unknown }).code === "REQUEST_CANCELLED") ||
          (controller.signal.aborted && err instanceof Error && err.name === "AbortError");
        if (isCancelled) {
          aiRequestIdRef.current = null;
          showInfo("AI request cancelled.");
        } else {
          showError(err);
        }
      } finally {
        if (abortRef.current === controller) {
          abortRef.current = null;
          setBusy(false);
        }
      }
    },
    [
      api,
      activeDocId,
      selected,
      selectedModelKey,
      sessionModels,
      appendChatEntry,
      triggerFit,
      setBusy,
      showInfo,
      showError
    ]
  );

  const handleApproveCommit = useCallback(async () => {
    if (!proposal) return;
    setBusy(true);
    try {
      const targetId = proposal.document_id ?? proposal.provenance.document_id ?? activeDocId;
      const res = await api.commitAiProposal(targetId, proposal);
      clearProposal();
      setRedoStack([]);
      await refreshAll(res.document.meta.id);
      if (res.document.meta.id === activeDocId && typeof api.listChatMessages === "function") {
        const rows = await api.listChatMessages(res.document.meta.id).catch(() => []);
        if (rows.length > 0) setChatHistory(mapRowsToEntries(rows));
      }
      setActiveTab("canvas");
      showInfo(
        `Approved & committed AI proposal to "${res.document.meta.title}" (rev ${res.document.document_revision}).`
      );
    } catch (err) {
      const handled = onRevisionConflict?.(err, {
        source: "ai_commit",
        docId: proposal.document_id ?? proposal.provenance?.document_id ?? activeDocId,
        expectedRevision: proposal.provenance?.base_document_revision,
        retryAiInput: lastRunInputRef.current?.input,
        imageLostOnRetry: lastRunInputRef.current?.imageLost
      });
      if (!handled) {
        if (isAlreadyDecidedProposalError(err)) {
          showError(
            new ApiClientError(err.status, err.code, "Proposal was already committed/decided.")
          );
        } else {
          showError(err);
        }
      }
    } finally {
      setBusy(false);
    }
  }, [
    api,
    activeDocId,
    proposal,
    clearProposal,
    setRedoStack,
    refreshAll,
    mapRowsToEntries,
    setActiveTab,
    setBusy,
    showInfo,
    showError,
    onRevisionConflict
  ]);

  const pageLayouts = proposal?.page_layouts ?? [];
  const previewLayout =
    (activePreviewPageId ? pageLayouts.find((l) => l.page_id === activePreviewPageId) : undefined) ??
    pageLayouts[0] ??
    proposal?.preview_layout ??
    proposal?.layout_preview ??
    null;
  const isVisualPreview = Boolean(
    proposal && visualPreviewActive && previewLayout && proposal.proposed_document
  );
  const canCommitProposal =
    proposal !== null &&
    (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");

  const previewDiff = useMemo<PreviewDiffSets | undefined>(() => {
    if (!isVisualPreview || !proposal?.diff) return undefined;
    const d = proposal.diff;
    const s = (arr?: string[]) => new Set(arr ?? []);
    return {
      addedNodes: s(d.added_nodes),
      updatedNodes: new Set([...(d.updated_nodes ?? []), ...(d.moved_nodes ?? [])]),
      deletedNodes: s(d.deleted_nodes),
      addedContainers: s(d.added_containers),
      updatedContainers: s(d.updated_containers),
      deletedContainers: s(d.deleted_containers),
      addedEdges: s(d.added_edges),
      updatedEdges: s(d.updated_edges),
      deletedEdges: s(d.deleted_edges)
    };
  }, [isVisualPreview, proposal]);

  return {
    aiMode,
    setAiMode,
    proposal,
    activePreviewPageId,
    setActivePreviewPageId,
    visualPreviewActive,
    setVisualPreviewActive,
    aiProgressEvents,
    chatHistory,
    appendChatEntry,
    clearHistory,
    handleSseAiProgress,
    clearProposal,
    cancelActiveRequest,
    handleRunAiProposal,
    handleApproveCommit,
    previewLayout,
    isVisualPreview,
    canCommitProposal,
    previewDiff,
    prefillPrompt,
    prefillPatchPrompt,
    clearPrefillPrompt
  };
}
