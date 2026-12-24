import React, { useMemo, useRef, useState } from "react";

import { IcoLayers, IcoLoader, IcoX } from "../SvgIcon";

import type { AiProgressEvent, ChatEntry, SessionModelProfile } from "../../api/types";
import type { RunAiProposalInput } from "../../hooks/ai/useAiArchitect";
import type { SelectedElement } from "../../hooks/canvas/useCanvasMutations";
import { ChatHistory } from "./ChatHistory";
import { resolveModelSelection } from "./models/providerPresets";

const IcoAskChat: React.FC<{ className?: string }> = ({ className }) => (
  <svg viewBox="0 0 16 16" className={className} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M3.5 2h9A1.5 1.5 0 0 1 14 3.5v6.5a1.5 1.5 0 0 1-1.5 1.5H5.5L2 14V3.5A1.5 1.5 0 0 1 3.5 2ZM6.6 5.1a1.45 1.45 0 0 1 2.85.45c0 .95-1.45 1.15-1.45 1.95M8 9.6h.01" />
  </svg>
);

export interface AskAiDrawerProps {
  hasActiveDoc: boolean;
  selected?: SelectedElement | null;
  busy: boolean;
  sessionModels: SessionModelProfile[];
  selectedModelKey: string;
  chatHistory: ChatEntry[];
  progressEvents?: AiProgressEvent[];
  onSelectModelKey: (key: string) => void;
  onAskQuestion: (opts: RunAiProposalInput) => void | Promise<boolean | void>;
  onCancel?: () => void;
  onClearHistory: () => void;
  onClose: () => void;
}

export const AskAiDrawer: React.FC<AskAiDrawerProps> = ({
  hasActiveDoc, selected = null, busy, sessionModels, selectedModelKey,
  chatHistory, progressEvents = [], onSelectModelKey, onAskQuestion,
  onCancel, onClearHistory, onClose
}) => {
  const [question, setQuestion] = useState("");
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const resolvedModel = useMemo(
    () => resolveModelSelection(selectedModelKey, sessionModels),
    [selectedModelKey, sessionModels]
  );

  const submit = () => {
    const q = question.trim();
    if (busy || !hasActiveDoc || !resolvedModel || !q) return;
    setQuestion("");
    const requestId = `web-ask-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    void onAskQuestion({
      mode: "ask", prompt: q, provider: resolvedModel.provider, model: resolvedModel.model,
      modelProfileId: resolvedModel.modelProfileId, requestId
    });
  };

  const isIdle = chatHistory.length === 0 && !busy && progressEvents.length === 0;

  return (
    <div data-testid="ask-ai-drawer" className="p2a-panel flex min-h-0 flex-1 flex-col overflow-hidden text-xs">
      <div className="shrink-0 border-b p2a-bdr p2a-bg-h px-4 py-3">
        <div className="p2a-row">
          <div className="flex min-w-0 items-center gap-2">
            <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border p2a-inf">
              <IcoAskChat className="h-4 w-4" />
            </span>
            <div className="flex min-w-0 items-center gap-2">
              <span className="truncate text-base font-semibold">Ask AI</span>
            </div>
          </div>
          <button type="button" data-testid="ask-ai-close-btn" onClick={onClose} aria-label="Close Ask AI panel" className="p2a-close shrink-0 rounded-lg">
            <IcoX className="h-4 w-4" />
          </button>
        </div>

        {selected && selected.type !== "edge" ? (
          <div data-testid="ask-selection-pill" className="p2a-inf p2a-pill mt-2 max-w-full border px-2.5 font-medium">
            <IcoLayers className="h-3 w-3 shrink-0" />
            <span className="truncate">Asking about: {selected.type} {selected.id}</span>
          </div>
        ) : null}
      </div>

      <div className="min-h-0 flex-1 overflow-y-auto p-4">
        <ChatHistory
          mode="ask" isIdle={isIdle} chatHistory={chatHistory} progressEvents={progressEvents}
          busy={busy} resolvedModelLabel={resolvedModel?.label}
          onClearHistory={onClearHistory}
        />
      </div>

      <div className="shrink-0 border-t p2a-bdr p2a-bg-h px-3.5 py-2.5">
        <form onSubmit={(e) => { e.preventDefault(); submit(); }} className="p2a-card overflow-hidden rounded-lg border p2a-bdr">
          <textarea
            ref={inputRef} aria-label="Ask AI Prompt" data-testid="ask-ai-input" rows={3} value={question}
            onChange={(e) => setQuestion(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                submit();
              }
            }}
            placeholder={hasActiveDoc ? "Ask about this AWS architecture, SPOFs, cost, security..." : "Open or generate a diagram to ask questions..."}
            className="p2a-chat-input block w-full resize-none bg-transparent px-3.5 pt-3 pb-2 text-sm leading-relaxed p2a-txt focus:outline-none"
          />
          <div className="flex items-center justify-between gap-2 border-t p2a-bdr-s p2a-bg-s px-2.5 py-2">
            <select aria-label="Ask AI Model" data-testid="ask-model-select" value={resolvedModel?.key ?? ""} onChange={(e) => e.target.value && onSelectModelKey(e.target.value)} className="p2a-input min-w-0 flex-1 truncate rounded-lg border px-2.5 py-1.5 text-xs font-medium">
              {sessionModels.map((m) => <option key={m.id} value={`profile:${m.id}`} className="p2a-option">{m.model_id} · {m.provider_preset}</option>)}
              {!resolvedModel ? <option value="" disabled className="p2a-option">No models — click API Keys</option> : null}
            </select>
            <div className="flex shrink-0 items-center gap-1.5">
              {busy && onCancel ? (
                <button type="button" data-testid="ask-cancel-btn" onClick={onCancel} className="p2a-btn-danger p2a-ib shrink-0 px-3 py-1.5 text-xs">Stop</button>
              ) : null}
              <button type="submit" disabled={busy || !hasActiveDoc || !resolvedModel || !question.trim()} className="p2a-inf shrink-0 inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-semibold disabled:opacity-40">
                {busy ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoAskChat className="h-3.5 w-3.5" />}
                <span className="sr-only">Ask AI Question</span>
                <span aria-hidden="true">Ask</span>
              </button>
            </div>
          </div>
        </form>
      </div>
    </div>
  );
};

export default AskAiDrawer;
