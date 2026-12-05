import React from "react";
import { ArrowUpRight, CheckCircle2, Loader2, Sparkles, XCircle } from "lucide-react";

import type { AiProgressEvent, ChatEntry } from "../../api/types";
import type { AiMode } from "../../hooks/useAiArchitect";
import { formatProgressText, GENERATE_TEMPLATES, PATCH_TEMPLATES } from "./providerPresets";

export type { ChatEntry };

interface ChatHistoryProps {
  mode: AiMode;
  isIdle: boolean;
  chatHistory: ChatEntry[];
  progressEvents: AiProgressEvent[];
  busy: boolean;
  resolvedModelLabel?: string;
  onFillTemplate: (prompt: string, title?: string) => void;
  onClearHistory: () => void;
}

export const ChatHistory: React.FC<ChatHistoryProps> = ({
  mode,
  isIdle,
  chatHistory,
  progressEvents,
  busy,
  resolvedModelLabel,
  onFillTemplate,
  onClearHistory
}) => {
  if (isIdle) {
    const templates = mode === "generate" ? GENERATE_TEMPLATES : PATCH_TEMPLATES;
    return (
      <div className="flex h-full flex-col justify-between gap-4">
        <div>
          <div className="flex flex-col items-center pt-3 pb-4 text-center">
            <div className="p2a-btn-accent flex h-11 w-11 items-center justify-center rounded-2xl border text-[#FF9900] shadow-xs">
              <Sparkles className="h-5 w-5" />
            </div>
            <h2 className="mt-3 text-[13px] font-semibold tracking-tight text-[var(--p2a-text)]">
              {mode === "generate"
                ? "Generate a new AWS architecture"
                : "Refine your AWS diagram"}
            </h2>
            <p className="mt-1 max-w-[268px] text-[11px] leading-relaxed text-[var(--p2a-text-muted)]">
              {mode === "generate"
                ? "Describe your workload or drop a screenshot — Rust validates every scope and computes clean layout."
                : "Describe semantic changes or drop a reference diagram — Rust preserves pinned positions and previews diffs."}
            </p>
          </div>

          <div className="mb-2 flex items-center justify-between">
            <span className="text-[10px] font-semibold tracking-wider text-[var(--p2a-text-muted)] uppercase">
              Starter Prompts
            </span>
            <span className="text-[10px] text-[var(--p2a-text-muted)]">Click to fill</span>
          </div>

          <div className="grid grid-cols-2 gap-2">
            {templates.map((tpl) => (
              <button
                key={tpl.label}
                type="button"
                onClick={() =>
                  onFillTemplate(tpl.prompt, "title" in tpl ? tpl.title : undefined)
                }
                className="p2a-card group flex flex-col justify-between rounded-xl border p-2.5 text-left transition hover:border-[#FF9900] hover:bg-[var(--p2a-surface-hover)]"
              >
                <div className="flex items-start justify-between gap-1">
                  <span className="text-[11px] font-semibold leading-snug text-[var(--p2a-text)]">
                    {tpl.label}
                  </span>
                  <ArrowUpRight className="h-3 w-3 shrink-0 text-[var(--p2a-text-muted)] transition group-hover:text-[#FF9900]" />
                </div>
                <span className="mt-1 line-clamp-2 text-[10px] leading-snug text-[var(--p2a-text-muted)]">
                  {tpl.subtitle}
                </span>
              </button>
            ))}
          </div>
        </div>

        <div className="rounded-xl border border-dashed border-[var(--p2a-border-strong)] bg-[var(--p2a-surface-subtle)] px-3 py-2 text-center text-[10px] leading-relaxed text-[var(--p2a-text-muted)]">
          AI never auto-commits or invents coordinates. Every change is validated by Rust and
          previewed as a diff.
        </div>
      </div>
    );
  }

  const latestProgress =
    progressEvents.length > 0 ? progressEvents[progressEvents.length - 1] : null;

  return (
    <div className="space-y-3">
      {chatHistory.length > 0 ? (
        <div data-testid="ai-chat-history" className="space-y-2">
          <div className="flex items-center justify-between">
            <span className="text-[10px] font-semibold tracking-wider text-[var(--p2a-text-muted)] uppercase">
              Conversation ({chatHistory.length})
            </span>
            <button
              type="button"
              data-testid="ai-clear-history-btn"
              aria-label="Clear chat history"
              disabled={busy}
              onClick={onClearHistory}
              className="rounded px-1.5 py-0.5 text-[10px] font-medium text-[var(--p2a-text-muted)] transition hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)] disabled:opacity-40"
            >
              Clear
            </button>
          </div>
          <div className="space-y-2">
            {chatHistory.map((item) =>
              item.role === "user" ? (
                <div key={item.id} className="flex justify-end">
                  <div className="p2a-btn-accent max-w-[90%] rounded-2xl rounded-br-sm border px-3 py-2 text-[11px] leading-relaxed">
                    <div className="mb-0.5 flex items-center justify-between gap-2 text-[9px] font-semibold tracking-wide uppercase opacity-75">
                      <span>{item.mode === "generate" ? "Generate" : "Patch"}</span>
                      {item.imageName ? (
                        <span className="truncate rounded bg-[var(--p2a-surface-input)] px-1 py-0.5 font-mono normal-case text-[var(--p2a-text)]">
                          img: {item.imageName}
                        </span>
                      ) : null}
                    </div>
                    <p className="break-words">{item.text}</p>
                  </div>
                </div>
              ) : (
                <div key={item.id} className="flex justify-start">
                  <div className="p2a-card max-w-[94%] rounded-2xl rounded-bl-sm border px-3 py-2 text-[11px] leading-relaxed shadow-2xs">
                    <div className="mb-1 flex items-center gap-1.5">
                      <span
                        className={`h-2 w-2 shrink-0 rounded-full ${
                          item.ok === false ? "bg-rose-500" : "bg-emerald-400"
                        }`}
                      />
                      <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[9px] font-semibold text-[var(--p2a-text-secondary)] uppercase">
                        {item.provider ?? "ai"}
                      </span>
                    </div>
                    <p className="break-words">{item.text}</p>
                  </div>
                </div>
              )
            )}
          </div>
        </div>
      ) : null}

      {busy || progressEvents.length > 0 ? (
        <div
          data-testid="ai-progress-feed"
          className="rounded-xl border border-amber-400/25 bg-[var(--p2a-code-bg)] px-3 py-2 text-[10px] text-slate-100 shadow-xs"
        >
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex min-w-0 items-center gap-1.5 font-medium">
              {busy ? (
                <span className="relative flex h-3 w-3 shrink-0 items-center justify-center">
                  <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-[#FF9900]/50" />
                  <Loader2 className="relative h-3 w-3 animate-spin text-[#FF9900]" />
                </span>
              ) : latestProgress?.stage === "failed" ? (
                <XCircle className="h-3.5 w-3.5 shrink-0 text-rose-400" />
              ) : (
                <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
              )}
              <span className="truncate">
                {latestProgress
                  ? formatProgressText(latestProgress)
                  : `Running ${resolvedModelLabel ?? "AI"} AI pipeline...`}
              </span>
            </span>
            {latestProgress && latestProgress.max_rounds > 0 ? (
              <span className="shrink-0 rounded-md bg-slate-800 px-1.5 py-0.5 font-mono text-[9px] text-amber-300">
                R{latestProgress.round}/{latestProgress.max_rounds}
              </span>
            ) : null}
          </div>
          {progressEvents.length > 1 ? (
            <div className="mt-1.5 space-y-0.5 border-t border-slate-800 pt-1.5 text-[9px] text-slate-400">
              {progressEvents.slice(-3, -1).map((ev, idx) => (
                <div key={`${ev.stage}-${ev.round}-${idx}`} className="truncate">
                  · {formatProgressText(ev)}
                </div>
              ))}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
};
