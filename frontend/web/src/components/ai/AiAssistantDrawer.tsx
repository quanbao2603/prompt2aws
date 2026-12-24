import React, { Suspense, lazy, useEffect, useMemo, useRef, useState } from "react";

import { IcoLayers, IcoSparkles, IcoX } from "../SvgIcon";

import type {
  AiProgressEvent,
  AiProposalDto,
  ByokTestResult,
  ChatEntry,
  DistillSpecRequest,
  DistillSpecResponse,
  SaveSessionModelInput,
  SessionModelProfile,
  TestSessionModelInput
} from "../../api/types";
import type { AiMode, RunAiProposalInput } from "../../hooks/ai/useAiArchitect";
import type { SelectedElement } from "../../hooks/canvas/useCanvasMutations";
import { ChatHistory } from "./ChatHistory";
import { PromptComposer, type AttachedImageState } from "./PromptComposer";
import { ProposalDiffCard } from "./ProposalDiffCard";
import { formatProposalChatSummary } from "./proposalViewModel";
import { resolveModelSelection } from "./models/providerPresets";

const SpecEditorModal = lazy(() => import("./SpecEditorModal"));

export type { AiMode };

export interface AiDrawerDocContext {
  hasActiveDoc: boolean;
  selected?: SelectedElement | null;
  busy: boolean;
}

export interface AiDrawerModeState {
  mode: AiMode;
  onModeChange: (mode: AiMode) => void;
}

export interface AiDrawerModelConfig {
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  onSelectModelKey: (key: string) => void;
  onSaveModel?: (input: SaveSessionModelInput) => Promise<SessionModelProfile>;
  onDeleteModel?: (id: string) => Promise<void>;
  onTestModel?: (input: TestSessionModelInput) => Promise<ByokTestResult>;
}

export interface AiDrawerProposalState {
  proposal: AiProposalDto | null;
  visualPreviewActive?: boolean;
  activePreviewPageId?: string;
  progressEvents?: AiProgressEvent[];
  onSelectPreviewPage?: (pageId: string) => void;
  onToggleVisualPreview?: (show: boolean) => void;
  onRunProposal: (opts: RunAiProposalInput) => void | Promise<boolean | void>;
  onDistillSpec?: (req: DistillSpecRequest, signal?: AbortSignal) => Promise<DistillSpecResponse>;
  onCancelRequest?: () => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
}

export interface AiDrawerChatState {
  chatHistory?: ChatEntry[];
  onAppendChatEntry?: (entry: ChatEntry) => void;
  onClearHistory?: () => void;
}

export interface AiDrawerPrefillState {
  prompt?: { nonce: number; text: string } | null;
  onConsumed?: () => void;
}

export interface AiAssistantDrawerProps {
  docContext: AiDrawerDocContext;
  modeState?: AiDrawerModeState;
  modelConfig: AiDrawerModelConfig;
  proposalState: AiDrawerProposalState;
  chatState?: AiDrawerChatState;
  prefill?: AiDrawerPrefillState;
  onClose?: () => void;
}

export const AiAssistantDrawer: React.FC<AiAssistantDrawerProps> = ({
  docContext,
  modeState,
  modelConfig,
  proposalState,
  chatState,
  prefill,
  onClose
}) => {
  const { hasActiveDoc, selected = null, busy } = docContext;
  const onModeChange = modeState?.onModeChange;
  const buildMode: "generate" | "patch" = hasActiveDoc ? "patch" : "generate";
  const {
    sessionModels,
    selectedModelKey,
    onSelectModelKey
  } = modelConfig;
  const {
    proposal,
    visualPreviewActive = false,
    activePreviewPageId,
    progressEvents = [],
    onSelectPreviewPage,
    onToggleVisualPreview,
    onRunProposal,
    onDistillSpec,
    onCancelRequest,
    onApproveCommit,
    onDiscardProposal
  } = proposalState;
  const { chatHistory: controlledChatHistory, onAppendChatEntry, onClearHistory } = chatState ?? {};
  const prefillPrompt = prefill?.prompt;
  const onPrefillConsumed = prefill?.onConsumed;

  const [specEditorOpen, setSpecEditorOpen] = useState(false);
  const [prompt, setPrompt] = useState("");
  const [attachedImage, setAttachedImage] = useState<AttachedImageState | null>(null);
  const [localChatHistory, setLocalChatHistory] = useState<ChatEntry[]>([]);
  const chatHistory = controlledChatHistory ?? localChatHistory;
  const promptInputRef = useRef<HTMLTextAreaElement | null>(null);
  const scrollEndRef = useRef<HTMLDivElement | null>(null);
  const lastProposalIdRef = useRef<string | null>(null);
  const prevHasActiveDocRef = useRef<boolean | null>(null);
  const lastPrefillNonceRef = useRef(0);
  const distillAbortRef = useRef<AbortController | null>(null);

  useEffect(() => () => distillAbortRef.current?.abort(), []);

  useEffect(() => {
    if (!prefillPrompt || prefillPrompt.nonce === lastPrefillNonceRef.current) return;
    lastPrefillNonceRef.current = prefillPrompt.nonce;
    setPrompt(prefillPrompt.text);
    promptInputRef.current?.focus();
    onPrefillConsumed?.();
  }, [prefillPrompt, onPrefillConsumed]);

  const resolvedModel = useMemo(() => resolveModelSelection(selectedModelKey, sessionModels), [selectedModelKey, sessionModels]);

  useEffect(() => {
    const nextKey = resolvedModel?.key ?? "";
    if (nextKey !== selectedModelKey) onSelectModelKey(nextKey);
  }, [resolvedModel?.key, selectedModelKey, onSelectModelKey]);

  useEffect(() => {
    if (prevHasActiveDocRef.current === hasActiveDoc) return;
    prevHasActiveDocRef.current = hasActiveDoc;
    onModeChange?.(hasActiveDoc ? "patch" : "generate");
  }, [hasActiveDoc, onModeChange]);

  const appendEntry = (entry: ChatEntry) =>
    onAppendChatEntry ? onAppendChatEntry(entry) : setLocalChatHistory((p) => (p.some((c) => c.id === entry.id) ? p : [...p, entry]));

  useEffect(() => {
    if (!proposal || proposal.proposal_id === lastProposalIdRef.current) return;
    lastProposalIdRef.current = proposal.proposal_id;
    const entryId = `a-${proposal.proposal_id}`;
    if (!chatHistory.some((c) => c.id === entryId)) {
      appendEntry({
        id: entryId,
        role: "assistant",
        provider: proposal.provenance.provider_id,
        text: formatProposalChatSummary(proposal),
        ok: proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval"
      });
    }
  }, [proposal, chatHistory, onAppendChatEntry]);

  useEffect(() => {
    if (chatHistory.length > 0 || proposal || progressEvents.length > 0) {
      scrollEndRef.current?.scrollIntoView?.({ behavior: "smooth", block: "end" });
    }
  }, [chatHistory.length, proposal?.proposal_id, progressEvents.length]);

  const mkReq = (p: string) => `${p}-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;

  const dispatchAi = async (modeArg: "generate" | "patch", titleArg: string | undefined, promptArg: string, extra?: { specMode?: import("../../api/types").LongSpecMode; maxPages?: number; image?: import("../../api/types").AiImageAttachment | null; imageName?: string }) => {
    if (busy || !resolvedModel || !promptArg) return;
    const requestId = mkReq("web-ai");
    appendEntry({
      id: `u-${requestId}`, role: "user", mode: modeArg, provider: resolvedModel.provider,
      text: promptArg.length > 240 ? `${promptArg.slice(0, 220)}... (${promptArg.length} chars)` : promptArg,
      imageName: extra?.imageName
    });
    setPrompt("");
    setAttachedImage(null);
    await onRunProposal({
      mode: modeArg, prompt: promptArg, provider: resolvedModel.provider, model: resolvedModel.model,
      modelProfileId: resolvedModel.modelProfileId, title: modeArg === "generate" ? titleArg : undefined,
      specMode: extra?.specMode, maxPages: extra?.maxPages, requestId, image: extra?.image ?? null
    });
  };

  const submitProposal = () => {
    void dispatchAi(
      buildMode,
      undefined,
      prompt.trim() || (attachedImage ? "Reconstruct this AWS architecture diagram." : ""),
      { image: attachedImage?.attachment ?? null, imageName: attachedImage?.fileName }
    );
  };

  const isIdle = chatHistory.length === 0 && !proposal && !busy && progressEvents.length === 0;

  return (
    <div data-testid="ai-assistant-drawer" className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs">
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
          <div className="shrink-0 border-b p2a-bdr p2a-bg-h px-4 pt-3.5 pb-2.5">
            <div className="p2a-row">
              <div className="flex min-w-0 items-center gap-2">
                <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg p2a-bg-aws"><IcoSparkles className="h-4 w-4" /></span>
                <div className="flex min-w-0 items-center gap-2">
                  <span className="truncate text-base font-semibold">AI Architect</span>
                </div>
              </div>
              {onClose ? <button type="button" onClick={onClose} aria-label="Close AI Architect panel" className="p2a-close shrink-0 rounded-lg"><IcoX className="h-4 w-4" /></button> : null}
            </div>

            {selected && selected.type !== "edge" ? (
              <div data-testid="ai-selection-pill" className="p2a-btn-accent p2a-pill mt-2 max-w-full px-2.5 font-medium">
                <IcoLayers className="h-3 w-3 shrink-0 p2a-aws" />
                <span className="truncate">Targeting: {selected.type} {selected.id}</span>
              </div>
            ) : null}
          </div>

          <div className="min-h-0 flex-1 overflow-y-auto p-4">
            <div className="p2a-s3">
              <ChatHistory
                mode={hasActiveDoc ? "auto" : "generate"} isIdle={isIdle} chatHistory={chatHistory} progressEvents={progressEvents} busy={busy} resolvedModelLabel={resolvedModel?.label}
                onClearHistory={onClearHistory ?? (() => setLocalChatHistory([]))}
              />
              {proposal ? (
                <ProposalDiffCard
                  proposal={proposal} visualPreviewActive={visualPreviewActive} activePreviewPageId={activePreviewPageId} busy={busy}
                  onSelectPreviewPage={onSelectPreviewPage} onToggleVisualPreview={onToggleVisualPreview} onApproveCommit={onApproveCommit} onDiscardProposal={onDiscardProposal}
                />
              ) : null}
              <div ref={scrollEndRef} />
            </div>
          </div>

          <PromptComposer
            hasActiveDoc={hasActiveDoc} prompt={prompt} attachedImage={attachedImage}
            sessionModels={sessionModels} resolvedModel={resolvedModel}
            busy={busy} promptInputRef={promptInputRef} onPromptChange={setPrompt} onAttachedImageChange={setAttachedImage}
            onSelectModelKey={onSelectModelKey} onOpenSpecEditor={() => setSpecEditorOpen(true)}
            onSubmit={submitProposal} onCancel={onCancelRequest}
          />
          {specEditorOpen ? (
            <Suspense fallback={null}>
              <SpecEditorModal
                open={specEditorOpen}
                initialTitle=""
                initialPrompt={prompt}
                busy={busy}
                hasModel={Boolean(resolvedModel)}
                modelLabel={resolvedModel?.label}
                onClose={() => {
                  distillAbortRef.current?.abort();
                  setSpecEditorOpen(false);
                }}
                onCancel={onCancelRequest}
                onCancelDistill={() => distillAbortRef.current?.abort()}
                onDistillSpec={
                  onDistillSpec && resolvedModel
                    ? async ({ prompt: rawPrompt }) => {
                        distillAbortRef.current?.abort();
                        const ctrl = new AbortController();
                        distillAbortRef.current = ctrl;
                        const requestId = mkReq("web-distill");
                        try {
                          return await onDistillSpec(
                            {
                              prompt: rawPrompt,
                              provider: resolvedModel.provider,
                              model: resolvedModel.model,
                              model_profile_id: resolvedModel.modelProfileId,
                              request_id: requestId
                            },
                            ctrl.signal
                          );
                        } finally {
                          if (distillAbortRef.current === ctrl) distillAbortRef.current = null;
                        }
                      }
                    : undefined
                }
                onSubmit={({ title: specTitle, prompt: specPrompt, specMode, maxPages }) => {
                  void dispatchAi("generate", specTitle, specPrompt, { specMode, maxPages });
                }}
              />
            </Suspense>
          ) : null}
        </div>
    </div>
  );
};
