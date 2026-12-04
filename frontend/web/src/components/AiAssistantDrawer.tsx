import React, { useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, KeyRound, ShieldCheck, Sparkles, X, XCircle } from "lucide-react";

import type { AiProposalDto, ByokStatusMap } from "../api/types";

export type AiMode = "patch" | "generate";

interface AiAssistantDrawerProps {
  hasActiveDoc: boolean;
  mode: AiMode;
  byokStatus: ByokStatusMap;
  proposal: AiProposalDto | null;
  busy: boolean;
  onModeChange: (mode: AiMode) => void;
  onRunProposal: (opts: {
    mode: AiMode;
    prompt: string;
    provider: string;
    model?: string;
    title?: string;
  }) => void;
  onApproveCommit: () => void;
  onDiscardProposal: () => void;
  onSaveByok: (provider: "openai" | "gemini", key: string | null) => Promise<void>;
  onClose?: () => void;
}

export const AiAssistantDrawer: React.FC<AiAssistantDrawerProps> = ({
  hasActiveDoc,
  mode,
  byokStatus,
  proposal,
  busy,
  onModeChange,
  onRunProposal,
  onApproveCommit,
  onDiscardProposal,
  onSaveByok,
  onClose
}) => {
  const [provider, setProvider] = useState("mock");
  const [model, setModel] = useState("");
  const [title, setTitle] = useState("Production AWS Architecture");
  const [prompt, setPrompt] = useState("Add CloudFront CDN in front of ALB and enable Multi-AZ RDS");
  const [showByok, setShowByok] = useState(false);
  const [byokProvider, setByokProvider] = useState<"openai" | "gemini">("openai");
  const [byokInput, setByokInput] = useState("");
  const [byokMessage, setByokMessage] = useState<string | null>(null);

  useEffect(() => {
    if (!hasActiveDoc && mode === "patch") {
      onModeChange("generate");
    } else if (hasActiveDoc && mode === "generate" && !proposal) {
      onModeChange("patch");
    }
    // Only auto-adjust mode when active doc presence flips.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [hasActiveDoc]);

  const handleSubmit = (e: React.FormEvent) => {
    e.preventDefault();
    if (!prompt.trim()) return;
    onRunProposal({
      mode,
      prompt: prompt.trim(),
      provider,
      model: model.trim() || undefined,
      title: mode === "generate" ? title.trim() || undefined : undefined
    });
  };

  const handleByokSave = async (clear: boolean) => {
    setByokMessage(null);
    await onSaveByok(byokProvider, clear ? null : byokInput.trim());
    setByokInput("");
    setByokMessage(clear ? `Cleared ${byokProvider} session key.` : `Loaded ${byokProvider} key into server RAM.`);
  };

  const canCommit =
    proposal !== null &&
    (proposal.status === "ready_for_approval" || proposal.status === "ReadyForApproval");

  return (
    <div className="flex min-h-0 flex-1 flex-col bg-slate-50/70 p-3 text-xs">
      <div className="mb-2 flex items-center justify-between">
        <div className="flex items-center gap-1.5 font-semibold text-slate-900">
          <Sparkles className="h-4 w-4 text-[#FF9900]" />
          <span>AI Architect (Preview → Approve)</span>
        </div>
        <div className="flex items-center gap-1">
          <button
            type="button"
            onClick={() => setShowByok((v) => !v)}
            className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium ${
              showByok ? "bg-[#232F3E] text-white" : "bg-slate-200 text-slate-700 hover:bg-slate-300"
            }`}
          >
            <KeyRound className="h-3 w-3" /> BYOK
          </button>
          {onClose ? (
            <button
              type="button"
              onClick={onClose}
              aria-label="Close AI Architect panel"
              title="Close AI panel"
              className="rounded p-0.5 text-slate-400 hover:bg-slate-200/70 hover:text-slate-700"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          ) : null}
        </div>
      </div>

      {showByok ? (
        <div className="mb-3 rounded-lg border border-slate-200 bg-white p-2.5 shadow-xs">
          <div className="mb-1.5 flex items-center justify-between">
            <span className="font-semibold text-slate-800">Session BYOK (RAM-Only)</span>
            <span className="inline-flex items-center gap-1 text-[10px] text-emerald-700">
              <ShieldCheck className="h-3 w-3" /> Never stored in browser
            </span>
          </div>
          <div className="mb-2 flex flex-wrap gap-1.5 text-[10px]">
            {(["mock", "ollama", "openai", "gemini"] as const).map((p) => (
              <span
                key={p}
                className={`rounded-full px-2 py-0.5 font-medium ${
                  byokStatus[p]
                    ? "bg-emerald-100 text-emerald-800"
                    : "bg-slate-100 text-slate-500"
                }`}
              >
                {p}: {byokStatus[p] ? "ready" : "not set"}
              </span>
            ))}
          </div>
          <div className="flex gap-1.5">
            <select
              value={byokProvider}
              onChange={(e) => setByokProvider(e.target.value as "openai" | "gemini")}
              className="rounded border border-slate-300 bg-white px-1.5 py-1 text-[11px]"
            >
              <option value="openai">OpenAI</option>
              <option value="gemini">Gemini</option>
            </select>
            <input
              type="password"
              autoComplete="off"
              value={byokInput}
              onChange={(e) => setByokInput(e.target.value)}
              placeholder="Paste API key (RAM only)"
              className="min-w-0 flex-1 rounded border border-slate-300 px-2 py-1 text-[11px]"
            />
          </div>
          <div className="mt-1.5 flex items-center gap-1.5">
            <button
              type="button"
              disabled={!byokInput.trim()}
              onClick={() => void handleByokSave(false)}
              className="rounded bg-[#232F3E] px-2 py-1 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
            >
              Set RAM Key
            </button>
            <button
              type="button"
              onClick={() => void handleByokSave(true)}
              className="rounded border border-slate-300 bg-white px-2 py-1 text-[11px] text-slate-700 hover:bg-slate-100"
            >
              Clear Key
            </button>
          </div>
          {byokMessage ? <p className="mt-1 text-[10px] text-emerald-700">{byokMessage}</p> : null}
        </div>
      ) : null}

      {/* Mode toggle */}
      <div className="mb-2 grid grid-cols-2 gap-1 rounded-md bg-slate-200/80 p-0.5">
        <button
          type="button"
          disabled={!hasActiveDoc}
          onClick={() => onModeChange("patch")}
          className={`rounded py-1 text-[11px] font-semibold transition disabled:opacity-40 ${
            mode === "patch" ? "bg-white text-slate-900 shadow-xs" : "text-slate-600"
          }`}
        >
          Patch Active Doc
        </button>
        <button
          type="button"
          onClick={() => onModeChange("generate")}
          className={`rounded py-1 text-[11px] font-semibold transition ${
            mode === "generate" ? "bg-white text-slate-900 shadow-xs" : "text-slate-600"
          }`}
        >
          Generate New
        </button>
      </div>

      <form onSubmit={handleSubmit} className="space-y-2">
        <div className="grid grid-cols-2 gap-1.5">
          <select
            aria-label="AI Provider"
            value={provider}
            onChange={(e) => setProvider(e.target.value)}
            className="rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          >
            <option value="mock">mock (Offline)</option>
            <option value="ollama">ollama (Local)</option>
            <option value="openai">openai {byokStatus.openai ? "✓" : "(key needed)"}</option>
            <option value="gemini">gemini {byokStatus.gemini ? "✓" : "(key needed)"}</option>
          </select>
          <input
            type="text"
            value={model}
            onChange={(e) => setModel(e.target.value)}
            placeholder="Model (optional)"
            className="rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          />
        </div>

        {mode === "generate" ? (
          <input
            type="text"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            placeholder="Architecture Title"
            className="w-full rounded border border-slate-300 bg-white px-2 py-1 text-xs"
          />
        ) : null}

        <textarea
          rows={3}
          value={prompt}
          onChange={(e) => setPrompt(e.target.value)}
          placeholder="Describe AWS architecture changes (Rust computes all layout coordinates)..."
          className="w-full resize-none rounded-md border border-slate-300 bg-white p-2 text-xs text-slate-800 focus:border-[#FF9900] focus:outline-none"
        />

        <button
          type="submit"
          disabled={busy || !prompt.trim()}
          className="flex w-full items-center justify-center gap-1.5 rounded-md bg-[#232F3E] py-1.5 text-xs font-semibold text-white hover:bg-slate-800 disabled:opacity-40"
        >
          <Sparkles className="h-3.5 w-3.5 text-[#FF9900]" />
          {mode === "generate" ? "Generate Preview" : "Propose Semantic Patch"}
        </button>
      </form>

      {/* Proposal Diff Review Card */}
      {proposal ? (
        <div
          data-testid="ai-proposal-card"
          className="mt-3 flex min-h-0 flex-1 flex-col overflow-y-auto rounded-lg border border-slate-200 bg-white p-2.5 shadow-xs"
        >
          <div className="flex items-center justify-between gap-2 border-b border-slate-100 pb-1.5">
            <span
              className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-bold ${
                canCommit ? "bg-emerald-100 text-emerald-800" : "bg-red-100 text-red-800"
              }`}
            >
              {canCommit ? (
                <CheckCircle2 className="h-3 w-3" />
              ) : (
                <XCircle className="h-3 w-3" />
              )}
              {proposal.status}
            </span>
            <span className="font-mono text-[10px] text-slate-500">
              {proposal.provenance.provider_id} · {proposal.rounds_used} round(s)
            </span>
          </div>

          {proposal.diff ? (
            <div className="mt-2 space-y-1.5">
              <div className="font-semibold text-slate-800">{proposal.diff.patch_summary}</div>
              {proposal.diff.has_destructive_deletes ? (
                <div className="flex items-center gap-1 rounded bg-red-50 px-2 py-1 text-[11px] font-medium text-red-700">
                  <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
                  Contains destructive deletes — review carefully.
                </div>
              ) : null}
              <ul className="max-h-40 space-y-0.5 overflow-y-auto rounded bg-slate-950 p-2 font-mono text-[10px]">
                {proposal.diff.bullet_lines.map((line, i) => {
                  const trimmed = line.trim();
                  const color =
                    trimmed.startsWith("+") || trimmed.toLowerCase().includes("add")
                      ? "text-emerald-400"
                      : trimmed.startsWith("-") || trimmed.toLowerCase().includes("delete")
                        ? "text-rose-400"
                        : "text-amber-300";
                  return (
                    <li key={i} className={color}>
                      {line}
                    </li>
                  );
                })}
              </ul>
            </div>
          ) : null}

          {proposal.validation && proposal.validation.issues.length > 0 ? (
            <div className="mt-2 space-y-1">
              <div className="text-[10px] font-semibold uppercase text-slate-500">
                Validation ({proposal.validation.issues.length})
              </div>
              {proposal.validation.issues.slice(0, 6).map((iss, i) => (
                <div
                  key={i}
                  className={`rounded px-1.5 py-1 text-[10px] ${
                    iss.severity === "error"
                      ? "bg-red-50 text-red-800"
                      : "bg-amber-50 text-amber-800"
                  }`}
                >
                  <span className="font-mono font-bold">{iss.code}</span>: {iss.message}
                </div>
              ))}
            </div>
          ) : null}

          <div className="mt-3 flex gap-1.5 pt-1">
            <button
              type="button"
              disabled={!canCommit || busy}
              onClick={onApproveCommit}
              className="flex-1 rounded-md bg-emerald-600 py-1.5 text-xs font-semibold text-white hover:bg-emerald-700 disabled:opacity-40"
            >
              Approve &amp; Commit
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={onDiscardProposal}
              className="rounded-md border border-slate-300 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
            >
              Discard
            </button>
          </div>
        </div>
      ) : (
        <p className="mt-3 rounded-lg border border-dashed border-slate-300 p-3 text-center text-[11px] text-slate-500">
          AI never auto-commits or computes coordinates. Every proposal is validated by Rust and
          shown as a diff for explicit approval.
        </p>
      )}
    </div>
  );
};
