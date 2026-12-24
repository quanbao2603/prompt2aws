import React, { useState } from "react";

import { IcoCheck, IcoCopy, IcoLoader, IcoSparkles, IcoX } from "../SvgIcon";

import type { AiProgressEvent, ChatEntry } from "../../api/types";
import type { AiMode } from "../../hooks/ai/useAiArchitect";
import { IdeCodeView } from "../code/IdeCodeView";
import { inferCodeLanguage } from "../code/syntaxHighlight";
import { formatProgressText } from "./models/providerPresets";

const CodeBlock: React.FC<{ code: string; lang?: string }> = ({ code, lang }) => {
  const [copied, setCopied] = useState(false);
  return (
    <div className="group relative my-1 rounded border p2a-bdr p2a-bg-s">
      <button
        type="button"
        data-testid="md-copy-code-btn"
        aria-label="Copy code"
        onClick={() => {
          void navigator.clipboard?.writeText(code).then(() => {
            setCopied(true);
            setTimeout(() => setCopied(false), 1200);
          }).catch(() => undefined);
        }}
        className="p2a-cbtn absolute top-1 right-1 z-10 px-1.5 py-0.5 p2a-xs"
      >
        {copied ? <IcoCheck className="h-3 w-3 p2a-tok" /> : <IcoCopy className="h-3 w-3" />}
        {copied ? "Copied" : "Copy"}
      </button>
      <IdeCodeView
        code={code}
        language={inferCodeLanguage(lang, undefined, code)}
        showLineNumbers={code.includes("\n")}
        compact
        className="rounded border-0"
      />
    </div>
  );
};

const splitRow = (line: string) =>
  line.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());

const isTableSep = (line: string) =>
  /^\|?(\s*:?-{3,}:?\s*\|)+\s*:?-{3,}:?\s*\|?$/.test(line.trim()) ||
  /^\|(\s*:?-{3,}:?\s*\|)+$/.test(line.trim());

function renderInline(text: string): React.ReactNode[] {
  return text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g).map((p, i) =>
    p.startsWith("`") && p.endsWith("`") && p.length > 2 ? (
      <code key={i} className="rounded p2a-bg-s px-1 font-mono p2a-xs">
        {p.slice(1, -1)}
      </code>
    ) : p.startsWith("**") && p.endsWith("**") && p.length > 4 ? (
      <strong key={i}>{p.slice(2, -2)}</strong>
    ) : (
      p
    )
  );
}

export const SafeMarkdown: React.FC<{ text: string }> = ({ text }) => {
  const blocks: React.ReactNode[] = [];
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  for (let i = 0; i < lines.length; ) {
    const trimmed = lines[i].trim();
    if (!trimmed) {
      i += 1;
    } else if (trimmed.startsWith("```")) {
      const lang = trimmed.slice(3).trim();
      const code: string[] = [];
      for (i += 1; i < lines.length && !lines[i].trimStart().startsWith("```"); i += 1) code.push(lines[i]);
      i += 1;
      blocks.push(<CodeBlock key={blocks.length} code={code.join("\n")} lang={lang} />);
    } else if (/^#{1,3}\s+/.test(trimmed)) {
      blocks.push(
        <div key={blocks.length} className="mt-1 font-semibold p2a-txt">
          {renderInline(trimmed.replace(/^#{1,3}\s+/, ""))}
        </div>
      );
      i += 1;
    } else if (trimmed.includes("|") && i + 1 < lines.length && isTableSep(lines[i + 1])) {
      const headers = splitRow(lines[i]);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim().includes("|")) rows.push(splitRow(lines[i++]));
      blocks.push(
        <div key={blocks.length} className="my-1 overflow-x-auto rounded border p2a-bdr">
          <table className="w-full border-collapse text-left text-xs">
            <thead>
              <tr className="border-b p2a-bdr p2a-bg-s">
                {headers.map((h, k) => <th key={k} className="px-2 py-1 font-semibold">{renderInline(h)}</th>)}
              </tr>
            </thead>
            <tbody>
              {rows.map((r, rIdx) => (
                <tr key={rIdx} className="border-t p2a-bdr">
                  {headers.map((_, k) => <td key={k} className="px-2 py-1">{renderInline(r[k] ?? "")}</td>)}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    } else if (/^[-*]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^[-*]\s+/.test(lines[i].trim())) items.push(lines[i++].trim().slice(2));
      blocks.push(
        <ul key={blocks.length} className="p2a-s1 my-1 pl-3">
          {items.map((item, j) => (
            <li key={j} className="break-words">• {renderInline(item)}</li>
          ))}
        </ul>
      );
    } else if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\d+\.\s+/.test(lines[i].trim())) {
        items.push(lines[i++].trim().replace(/^\d+\.\s+/, ""));
      }
      blocks.push(
        <ol key={blocks.length} className="p2a-s1 my-1 list-decimal pl-5">
          {items.map((item, j) => (
            <li key={j} className="break-words">{renderInline(item)}</li>
          ))}
        </ol>
      );
    } else {
      blocks.push(<p key={blocks.length} className="my-0.5 break-words">{renderInline(lines[i++])}</p>);
    }
  }
  return <div data-testid="safe-markdown" className="p2a-s1">{blocks}</div>;
};

const IDLE_COPY = {
  auto: ["Build & refine AWS architecture", "Describe a new system or changes to this diagram — AI decides new vs extend."],
  generate: ["Generate a new AWS architecture", "Describe workload or drop screenshot — Rust validates layout."],
  ask: ["Ask about this architecture", "Ask questions about your current architecture."],
  patch: ["Refine your AWS diagram", "Describe changes or drop diagram — pinned positions stay intact."]
} as const;

export type ChatHistoryMode = AiMode | "auto";
export type { ChatEntry };

interface ChatHistoryProps {
  mode: ChatHistoryMode;
  isIdle: boolean;
  chatHistory: ChatEntry[];
  progressEvents: AiProgressEvent[];
  busy: boolean;
  resolvedModelLabel?: string;
  onClearHistory: () => void;
}

export const ChatHistory: React.FC<ChatHistoryProps> = ({
  mode,
  isIdle,
  chatHistory,
  progressEvents,
  busy,
  resolvedModelLabel,
  onClearHistory
}) => {
  if (isIdle) {
    const [heading, subtitle] = IDLE_COPY[mode];
    return (
      <div className="flex h-full flex-col items-center justify-center py-8 text-center">
        <div className="p2a-btn-accent flex h-10 w-10 items-center justify-center rounded-xl border p2a-aws"><IcoSparkles className="h-5 w-5" /></div>
        <h2 className="mt-2 text-base font-semibold p2a-txt">{heading}</h2>
        <p className="mt-1 max-w-sm text-xs p2a-muted">{subtitle}</p>
      </div>
    );
  }

  const latestProgress =
    progressEvents.length > 0 ? progressEvents[progressEvents.length - 1] : null;

  return (
    <div className="p2a-s3">
      {chatHistory.length > 0 ? (
        <div data-testid="ai-chat-history" className="p2a-s2">
          <div className="flex items-center justify-between">
            <span className="p2a-xs font-semibold p2a-muted uppercase">
              Conversation ({chatHistory.length})
            </span>
            <button
              type="button"
              data-testid="ai-clear-history-btn"
              aria-label="Clear chat history"
              disabled={busy}
              onClick={onClearHistory}
              className="p2a-tr rounded px-1.5 py-0.5 p2a-xs font-medium p2a-muted p2a-hov p2a-htxt disabled:opacity-40"
            >
              Clear
            </button>
          </div>
          <div className="p2a-s2">
            {chatHistory.map((item) =>
              item.role === "user" ? (
                <div key={item.id} className="flex justify-end">
                  <div className="p2a-btn-accent max-w-11/12 rounded-lg border px-3.5 py-2.5 text-sm leading-relaxed">
                    <div className="mb-1 flex items-center justify-between gap-2 p2a-xs font-semibold uppercase opacity-75">
                      <span>{item.mode === "generate" ? "New" : item.mode === "ask" ? "Ask" : "Build"}</span>
                      {item.imageName ? <span className="truncate rounded p2a-sin px-1 font-mono p2a-txt">img: {item.imageName}</span> : null}
                    </div>
                    <p className="break-words">{item.text}</p>
                  </div>
                </div>
              ) : (
                <div key={item.id} className="flex justify-start">
                  <div className="p2a-card max-w-11/12 rounded-lg border px-3.5 py-2.5 text-sm leading-relaxed">
                    <div className="mb-1.5 flex items-center gap-1.5">
                      <span className={`h-2 w-2 shrink-0 rounded-full ${item.ok === false ? "bg-red-600" : "bg-emerald-500"}`} />
                      <span className="rounded p2a-bg-ch px-1.5 py-0.5 font-mono p2a-xs font-semibold p2a-sub uppercase">{item.provider ?? "ai"}</span>
                      {item.streaming ? <span data-testid="ai-streaming-badge" className="p2a-xs p2a-aws">Streaming...</span> : null}
                    </div>
                    {item.mode === "ask" ? <SafeMarkdown text={item.text} /> : <p className="break-words">{item.text}</p>}
                  </div>
                </div>
              )
            )}
          </div>
        </div>
      ) : null}

      {busy || progressEvents.length > 0 ? (
        <div data-testid="ai-progress-feed" className="rounded-xl border p2a-b-aws p2a-code px-3.5 py-2.5 text-xs text-slate-100">
          <div className="flex items-center justify-between gap-2">
            <span className="inline-flex min-w-0 items-center gap-1.5 font-medium">
              {busy ? (
                <span className="relative flex h-3 w-3 shrink-0 items-center justify-center">
                  <span className="absolute inline-flex h-full w-full rounded-full p2a-bg-aws opacity-40" />
                  <IcoLoader className="relative h-3 w-3 animate-spin p2a-aws" />
                </span>
              ) : latestProgress?.stage === "failed" ? <IcoX className="h-3.5 w-3.5 shrink-0 p2a-terr" /> : <IcoCheck className="h-3.5 w-3.5 shrink-0 p2a-tok" />}
              <span className="truncate">{latestProgress ? formatProgressText(latestProgress) : `Running ${resolvedModelLabel ?? "AI"} AI pipeline...`}</span>
            </span>
            {latestProgress && latestProgress.max_rounds > 0 ? <span className="shrink-0 rounded-md bg-slate-800 px-1.5 py-0.5 font-mono p2a-xs p2a-aws">R{latestProgress.round}/{latestProgress.max_rounds}</span> : null}
          </div>
          {progressEvents.length > 1 ? (
            <div className="p2a-s1 mt-1.5 border-t border-slate-600 pt-1.5 p2a-xs p2a-muted">
              {progressEvents.slice(-3, -1).map((ev, idx) => <div key={`${ev.stage}-${ev.round}-${idx}`} className="truncate">· {formatProgressText(ev)}</div>)}
            </div>
          ) : null}
        </div>
      ) : null}
    </div>
  );
};
