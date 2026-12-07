import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";
import { Sparkles, Target, X } from "lucide-react";

import type {
  AiProgressEvent,
  AiProposalDto,
  ByokTestResult,
  ChatEntry,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import type { AiMode, RunAiProposalInput } from "../../hooks/useAiArchitect";
import type { SelectedElement } from "../../hooks/useCanvasMutations";
import { resolveModelSelection } from "../../hooks/useSessionModels";
import { ChatHistory } from "./ChatHistory";
import { PromptComposer, type AttachedImageState } from "./PromptComposer";
import { ProposalDiffCard } from "./ProposalDiffCard";
import { pickNextVisibleModelKey } from "./providerPresets";

const AiModelsSidebar = lazy(() => import("./AiModelsSidebar"));
const SpecEditorModal = lazy(() => import("./SpecEditorModal"));

export type { AiMode };

export interface AiAssistantDrawerProps {
  hasActiveDoc: boolean;
  mode: AiMode;
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  hiddenBuiltins?: string[];
  proposal: AiProposalDto | null;
  visualPreviewActive?: boolean;
  activePreviewPageId?: string;
  selected?: SelectedElement | null;
  progressEvents?: AiProgressEvent[];
  chatHistory?: ChatEntry[];
  busy: boolean;
  onModeChange: (mode: AiMode) => void;
  onSelectModelKey: (key: string) => void;
  onHiddenBuiltinsChange?: (next: string[]) => void;
  onSaveModel: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel: (id: string) => Promise<void>;
  onTestModel: (input: TestSessionModelInput) => Promise<ByokTestResult>;
  onSelectPreviewPage?: (pageId: string) => void;
  onToggleVisualPreview?: (show: boolean) => void;
  onRunProposal: (opts: RunAiProposalInput) => void;
  onCancelRequest?: () => void;
  onAppendChatEntry?: (entry: ChatEntry) => void;
  onClearHistory?: () => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
  onClose?: () => void;
  prefillPrompt?: { nonce: number; text: string } | null;
  onPrefillConsumed?: () => void;
}

export const AiAssistantDrawer: React.FC<AiAssistantDrawerProps> = ({
  hasActiveDoc,
  mode,
  sessionModels,
  selectedModelKey,
  hiddenBuiltins = [],
  proposal,
  visualPreviewActive = false,
  activePreviewPageId,
  selected = null,
  progressEvents = [],
  chatHistory: controlledChatHistory,
  busy,
  onModeChange,
  onSelectModelKey,
  onHiddenBuiltinsChange,
  onSaveModel,
  onDeleteModel,
  onTestModel,
  onSelectPreviewPage,
  onToggleVisualPreview,
  onRunProposal,
  onCancelRequest,
  onAppendChatEntry,
  onClearHistory,
  onApproveCommit,
  onDiscardProposal,
  onClose,
  prefillPrompt,
  onPrefillConsumed
}) => {
  const [activeView, setActiveView] = useState<"architect" | "models">("architect");
  const [specEditorOpen, setSpecEditorOpen] = useState(false);
  const [title, setTitle] = useState("Production AWS Architecture");
  const [prompt, setPrompt] = useState(
    "Add CloudFront CDN in front of ALB and enable Multi-AZ RDS"
  );
  const [attachedImage, setAttachedImage] = useState<AttachedImageState | null>(null);
  const [localChatHistory, setLocalChatHistory] = useState<ChatEntry[]>([]);
  const chatHistory = controlledChatHistory ?? localChatHistory;
  const promptInputRef = useRef<HTMLTextAreaElement | null>(null);
  const scrollEndRef = useRef<HTMLDivElement | null>(null);
  const lastProposalIdRef = useRef<string | null>(null);
  const prevHasActiveDocRef = useRef<boolean | null>(null);
  const lastPrefillNonceRef = useRef(0);
  const pendingFocusRef = useRef(false);

  useEffect(() => {
    if (!prefillPrompt || prefillPrompt.nonce === lastPrefillNonceRef.current) return;
    lastPrefillNonceRef.current = prefillPrompt.nonce;
    setActiveView("architect");
    setPrompt(prefillPrompt.text);
    if (promptInputRef.current) {
      promptInputRef.current.focus();
    } else {
      pendingFocusRef.current = true;
    }
    onPrefillConsumed?.();
  }, [prefillPrompt, onPrefillConsumed]);

  useEffect(() => {
    if (pendingFocusRef.current && activeView === "architect") {
      pendingFocusRef.current = false;
      promptInputRef.current?.focus();
    }
  }, [activeView]);

  const showBuiltinMock = !hiddenBuiltins.includes("builtin:mock");
  const showBuiltinOllama = !hiddenBuiltins.includes("builtin:ollama");

  const resolvedModel = useMemo(
    () => resolveModelSelection(selectedModelKey, sessionModels, hiddenBuiltins),
    [selectedModelKey, sessionModels, hiddenBuiltins]
  );

  useEffect(() => {
    const nextKey = resolvedModel?.key ?? "";
    if (nextKey !== selectedModelKey) {
      onSelectModelKey(nextKey);
    }
  }, [resolvedModel?.key, selectedModelKey, onSelectModelKey]);

  // Auto-adjust mode only when document presence flips (no lint suppressions).
  useEffect(() => {
    if (prevHasActiveDocRef.current === hasActiveDoc) return;
    prevHasActiveDocRef.current = hasActiveDoc;
    if (!hasActiveDoc && (mode === "patch" || mode === "ask")) {
      onModeChange("generate");
    } else if (hasActiveDoc && mode === "generate" && !proposal) {
      onModeChange("patch");
    }
  }, [hasActiveDoc, mode, proposal, onModeChange]);

  useEffect(() => {
    if (!proposal || proposal.proposal_id === lastProposalIdRef.current) return;
    lastProposalIdRef.current = proposal.proposal_id;
    const d = proposal.diff;
    const summary = d?.patch_summary ?? d?.summary ?? `Proposal ${proposal.status}`;
    const counts = [
      d?.added_nodes?.length ? `+${d.added_nodes.length}n` : "",
      d?.added_containers?.length ? `+${d.added_containers.length}c` : "",
      d?.added_edges?.length ? `+${d.added_edges.length}e` : ""
    ].filter(Boolean);
    const entryId = `a-${proposal.proposal_id}`;
    if (chatHistory.some((c) => c.id === entryId)) return;
    appendEntry({
      id: entryId,
      role: "assistant",
      provider: proposal.provenance.provider_id,
      text: `${summary}${counts.length ? ` (${counts.join(", ")})` : ""} · ${proposal.rounds_used}r`,
      ok: proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval"
    });
  }, [proposal, chatHistory, onAppendChatEntry]);

  useEffect(() => {
    if (chatHistory.length > 0 || proposal || progressEvents.length > 0) {
      scrollEndRef.current?.scrollIntoView?.({ behavior: "smooth", block: "end" });
    }
  }, [chatHistory.length, proposal?.proposal_id, progressEvents.length]);

  const handleHideBuiltin = (key: string) => {
    const nextHidden = hiddenBuiltins.includes(key) ? hiddenBuiltins : [...hiddenBuiltins, key];
    onHiddenBuiltinsChange?.(nextHidden);
    if (selectedModelKey === key || !resolvedModel) {
      onSelectModelKey(pickNextVisibleModelKey(sessionModels, nextHidden));
    }
  };

  const handleRestoreBuiltins = () => {
    onHiddenBuiltinsChange?.([]);
    if (!resolvedModel || !selectedModelKey) {
      onSelectModelKey(pickNextVisibleModelKey(sessionModels, []));
    }
  };

  const handleDeleteModel = async (id: string) => {
    await onDeleteModel(id);
    if (selectedModelKey === `profile:${id}`) {
      const remaining = sessionModels.filter((m) => m.id !== id);
      onSelectModelKey(pickNextVisibleModelKey(remaining, hiddenBuiltins));
    }
  };

  const dispatchAi = (modeArg: AiMode, titleArg: string | undefined, promptArg: string, extra?: { specMode?: import("../../api/types").LongSpecMode; maxPages?: number; image?: import("../../api/types").AiImageAttachment | null; imageName?: string }) => {
    if (busy || !resolvedModel || (modeArg === "ask" && !hasActiveDoc) || !promptArg) return;
    const requestId = `web-ai-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    appendEntry({
      id: `u-${requestId}`,
      role: "user",
      mode: modeArg,
      provider: resolvedModel.provider,
      text: promptArg.length > 240 ? `${promptArg.slice(0, 220)}... (${promptArg.length} chars)` : promptArg,
      imageName: extra?.imageName
    });
    onRunProposal({
      mode: modeArg,
      prompt: promptArg,
      provider: resolvedModel.provider,
      model: resolvedModel.model,
      modelProfileId: resolvedModel.modelProfileId,
      title: modeArg === "generate" ? titleArg : undefined,
      specMode: extra?.specMode,
      maxPages: extra?.maxPages,
      requestId,
      image: extra?.image ?? null
    });
  };

  const submitProposal = () => {
    const isAsk = mode === "ask";
    const p = prompt.trim() || (attachedImage && !isAsk ? "Reconstruct this AWS architecture diagram." : "");
    dispatchAi(mode, title.trim() || undefined, p, isAsk ? undefined : { image: attachedImage?.attachment ?? null, imageName: attachedImage?.fileName });
  };

  const appendEntry = (entry: ChatEntry) =>
    onAppendChatEntry
      ? onAppendChatEntry(entry)
      : setLocalChatHistory((prev) => (prev.some((c) => c.id === entry.id) ? prev : [...prev, entry]));

  const isIdle = chatHistory.length === 0 && !proposal && !busy && progressEvents.length === 0;

  const toggleClass = (active: boolean) =>
    `rounded-lg py-1.5 text-[11px] font-semibold ${
      active
        ? "bg-[var(--p2a-surface-active)] text-[var(--p2a-text)] ring-1 ring-[var(--p2a-border-strong)]"
        : "text-[var(--p2a-text-muted)]"
    }`;

  return (
    <div
      data-testid="ai-assistant-drawer"
      className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs"
    >
      {activeView === "models" ? (
        <Suspense
          fallback={
            <div className="flex flex-1 items-center justify-center text-xs text-[var(--p2a-text-muted)]">
              Loading AI Models...
            </div>
          }
        >
          <AiModelsSidebar
            sessionModels={sessionModels}
            selectedModelKey={resolvedModel?.key ?? ""}
            hiddenBuiltins={hiddenBuiltins}
            busy={busy}
            onSelectModelKey={onSelectModelKey}
            onHideBuiltin={handleHideBuiltin}
            onRestoreBuiltins={handleRestoreBuiltins}
            onSaveModel={onSaveModel}
            onDeleteModel={handleDeleteModel}
            onTestModel={onTestModel}
            onBack={() => setActiveView("architect")}
            onClose={onClose}
          />
        </Suspense>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
          <div className="shrink-0 border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-header)] px-3.5 pt-3 pb-2.5">
            <div className="flex items-center justify-between gap-2">
              <div className="flex min-w-0 items-center gap-2">
                <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-[#FF9900] text-slate-950">
                  <Sparkles className="h-3.5 w-3.5" />
                </span>
                <div className="flex min-w-0 items-center gap-1.5">
                  <span className="truncate text-[13px] font-semibold text-[var(--p2a-text)]">AI Architect</span>
                  <span className="p2a-btn-accent shrink-0 rounded-full border px-1.5 py-0.5 text-[9px] font-semibold">Preview → Approve</span>
                </div>
              </div>
              {onClose ? (
                <button type="button" onClick={onClose} aria-label="Close AI Architect panel" className="shrink-0 rounded-lg p-1 text-[var(--p2a-text-muted)]">
                  <X className="h-3.5 w-3.5" />
                </button>
              ) : null}
            </div>

            <div className="mt-2.5 grid grid-cols-3 gap-1 rounded-xl border border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] p-0.5">
              {([
                ["ask", "Ask", !hasActiveDoc, undefined],
                ["patch", "Patch", !hasActiveDoc, undefined],
                ["generate", "Generate", false, "Generate New"]
              ] as const).map(([m, lbl, dis, aria]) => (
                <button
                  key={m}
                  type="button"
                  disabled={dis}
                  aria-label={aria}
                  onClick={() => onModeChange(m)}
                  className={`${toggleClass(mode === m)} disabled:cursor-not-allowed disabled:opacity-40`}
                >
                  {lbl}
                </button>
              ))}
            </div>

            {(mode === "patch" || mode === "ask") && selected && selected.type !== "edge" ? (
              <div
                data-testid="ai-selection-pill"
                className="p2a-btn-accent mt-2 inline-flex max-w-full items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[10px] font-medium"
              >
                <Target className="h-3 w-3 shrink-0 text-[#FF9900]" />
                <span className="truncate">
                  Targeting: {selected.type} {selected.id}
                </span>
              </div>
            ) : null}
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto px-3.5 py-3">
            <div className="space-y-3">
              <ChatHistory
                mode={mode}
                isIdle={isIdle}
                chatHistory={chatHistory}
                progressEvents={progressEvents}
                busy={busy}
                resolvedModelLabel={resolvedModel?.label}
                onFillTemplate={(nextPrompt, nextTitle) => {
                  if (nextTitle) setTitle(nextTitle);
                  setPrompt(nextPrompt);
                  promptInputRef.current?.focus();
                }}
                onClearHistory={onClearHistory ?? (() => setLocalChatHistory([]))}
              />

              {proposal ? (
                <ProposalDiffCard
                  proposal={proposal}
                  visualPreviewActive={visualPreviewActive}
                  activePreviewPageId={activePreviewPageId}
                  busy={busy}
                  onSelectPreviewPage={onSelectPreviewPage}
                  onToggleVisualPreview={onToggleVisualPreview}
                  onApproveCommit={onApproveCommit}
                  onDiscardProposal={onDiscardProposal}
                />
              ) : null}
              <div ref={scrollEndRef} />
            </div>
          </div>

          <PromptComposer
            hasActiveDoc={hasActiveDoc}
            mode={mode}
            title={title}
            prompt={prompt}
            attachedImage={attachedImage}
            sessionModels={sessionModels}
            resolvedModel={resolvedModel}
            showBuiltinMock={showBuiltinMock}
            showBuiltinOllama={showBuiltinOllama}
            busy={busy}
            promptInputRef={promptInputRef}
            onTitleChange={setTitle}
            onPromptChange={setPrompt}
            onAttachedImageChange={setAttachedImage}
            onSelectModelKey={onSelectModelKey}
            onOpenModels={() => setActiveView("models")}
            onOpenSpecEditor={() => setSpecEditorOpen(true)}
            onSubmit={submitProposal}
            onCancel={onCancelRequest}
          />
          {specEditorOpen ? (
            <Suspense fallback={null}>
              <SpecEditorModal
                open={specEditorOpen}
                initialTitle={title}
                initialPrompt={prompt}
                busy={busy}
                hasModel={Boolean(resolvedModel)}
                onClose={() => setSpecEditorOpen(false)}
                onCancel={onCancelRequest}
                onSubmit={({ title: specTitle, prompt: specPrompt, specMode, maxPages }) => {
                  setTitle(specTitle);
                  dispatchAi("generate", specTitle, specPrompt, { specMode, maxPages });
                }}
              />
            </Suspense>
          ) : null}
        </div>
      )}
    </div>
  );
};
