import React, { useMemo, useRef, useState } from "react";
import { AlertTriangle, Sparkles, Upload, X } from "lucide-react";
import type { LongSpecMode } from "../../api/types";

export const MAX_SPEC_BYTES = 1_048_576;
export const MAX_SPEC_CHARS = 200_000;
const INP = "p2a-input rounded border px-2 py-1 text-xs";

export interface SpecEditorModalProps {
  open: boolean;
  initialTitle: string;
  initialPrompt: string;
  busy: boolean;
  hasModel: boolean;
  onClose: () => void;
  onSubmit: (opts: { title: string; prompt: string; specMode: LongSpecMode; maxPages: number }) => void;
  onCancel?: () => void;
}

export const SpecEditorModal: React.FC<SpecEditorModalProps> = ({
  open, initialTitle, initialPrompt, busy, hasModel, onClose, onSubmit, onCancel
}) => {
  const [title, setTitle] = useState(initialTitle || "Long-Spec AWS Architecture");
  const [text, setText] = useState(initialPrompt);
  const [specMode, setSpecMode] = useState<LongSpecMode>("auto");
  const [maxPages, setMaxPages] = useState(4);
  const [fileError, setFileError] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);

  const m = useMemo(() => {
    const chars = [...text].length;
    const bytes = new TextEncoder().encode(text).length;
    return { chars, bytes, tok: Math.ceil(bytes / 4), sec: (text.match(/^#{1,4}\s+\S/gm) ?? []).length };
  }, [text]);

  if (!open) return null;
  const overBytes = m.bytes > MAX_SPEC_BYTES;
  const overLimit = overBytes || m.chars > MAX_SPEC_CHARS;

  const handleSpecFile = (file: File | null | undefined) => {
    setFileError(null);
    if (!file) return;
    if (!/\.(md|txt)$/i.test(file.name)) return setFileError("Use .md or .txt.");
    if (file.size > MAX_SPEC_BYTES) return setFileError("Exceeds 1 MiB.");
    const r = new FileReader();
    r.onload = () => {
      if (!(r.result instanceof ArrayBuffer)) return setFileError("Read error.");
      try {
        const s = new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(r.result));
        if ([...s].length > MAX_SPEC_CHARS) return setFileError("Exceeds 200K chars.");
        setText(s);
      } catch {
        setFileError("Invalid UTF-8.");
      }
    };
    r.onerror = () => setFileError("Read error.");
    r.readAsArrayBuffer(file);
  };

  return (
    <div data-testid="spec-editor-modal" role="dialog" aria-label="Long-Spec Editor" onClick={onClose} className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4">
      <div onClick={(e) => e.stopPropagation()} className="p2a-drawer flex w-full max-w-2xl flex-col overflow-hidden rounded-xl border">
        <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-4 py-2">
          <div>
            <h2 className="text-sm font-bold text-[var(--p2a-text)]">Long-Spec PRD Editor</h2>
            <p className="text-[11px] text-[var(--p2a-text-muted)]">.md/.txt · ≤200K chars / 1 MiB</p>
          </div>
          <button type="button" aria-label="Close Spec Editor" onClick={onClose} className="p-1 text-[var(--p2a-text-muted)]"><X className="h-4 w-4" /></button>
        </div>
        <div className="flex flex-wrap items-center gap-1.5 border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] px-4 py-2 text-xs">
          <input aria-label="Spec Architecture Title" value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Title" className={`${INP} flex-1`} />
          <select aria-label="Spec Mode" data-testid="spec-mode-select" value={specMode} onChange={(e) => setSpecMode(e.target.value as LongSpecMode)} className={INP}>
            {[["auto", "Auto"], ["standard", "Standard"], ["single_page", "Single Page"], ["multi_page", "Multi-Page"]].map(([v, l]) => (
              <option key={v} value={v} className="p2a-option">{l}</option>
            ))}
          </select>
          <select aria-label="Max Pages" data-testid="spec-max-pages-select" value={maxPages} disabled={specMode === "standard" || specMode === "single_page"} onChange={(e) => setMaxPages(Number(e.target.value))} className={`${INP} disabled:opacity-40`}>
            {[1, 2, 3, 4].map((n) => <option key={n} value={n} className="p2a-option">{n}p</option>)}
          </select>
          <input ref={fileRef} type="file" accept=".md,.txt" data-testid="spec-file-input" className="hidden" onChange={(e) => { handleSpecFile(e.target.files?.[0]); e.target.value = ""; }} />
          <button type="button" onClick={() => fileRef.current?.click()} className={`${INP} inline-flex items-center gap-1`}><Upload className="h-3.5 w-3.5" /> .md/.txt</button>
        </div>
        <div onDragOver={(e) => e.preventDefault()} onDrop={(e) => { e.preventDefault(); handleSpecFile(e.dataTransfer.files?.[0]); }} className="flex flex-col p-3">
          <textarea aria-label="Long-Spec Markdown Input" data-testid="spec-textarea" rows={12} value={text} onChange={(e) => { setText(e.target.value); setFileError(null); }} placeholder="Paste Markdown PRD or drop .md/.txt..." className="p2a-input w-full resize-none rounded-xl border p-3 font-mono text-xs" />
          <div data-testid="spec-counters" className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[11px] text-[var(--p2a-text-muted)]">
            <span>{m.chars}/{MAX_SPEC_CHARS} chars · {m.bytes}/{MAX_SPEC_BYTES} B · ~{m.tok} tok · {m.sec} sections</span>
            {(m.chars > 2_000 || m.bytes > 8_192) && !overLimit ? <span data-testid="spec-long-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 text-[10px] font-semibold">Long-spec mode</span> : null}
          </div>
          {fileError || overLimit ? (
            <div data-testid="spec-admission-error" className="p2a-badge-danger mt-2 flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs">
              <AlertTriangle className="h-3.5 w-3.5 shrink-0" />
              <span>{fileError ?? (overBytes ? `Exceeds 1 MiB (${m.bytes} B).` : `Exceeds 200K chars (${m.chars}).`)}</span>
            </div>
          ) : null}
        </div>
        <div className="flex items-center justify-end gap-2 border-t border-[var(--p2a-border)] px-4 py-2">
          {busy && onCancel ? <button type="button" data-testid="spec-cancel-btn" onClick={onCancel} className="p2a-btn-danger rounded-lg border px-3 py-1.5 text-xs font-semibold">Stop</button> : null}
          <button type="button" data-testid="spec-submit-btn" disabled={busy || !hasModel || !text.trim() || overLimit} onClick={() => { onSubmit({ title: title.trim() || "Long-Spec AWS Architecture", prompt: text, specMode, maxPages }); onClose(); }} className="inline-flex items-center gap-1.5 rounded-lg bg-[#FF9900] px-3 py-1.5 text-xs font-semibold text-slate-950 disabled:opacity-40">
            <Sparkles className="h-3.5 w-3.5" /> Generate Preview
          </button>
        </div>
      </div>
    </div>
  );
};

export default SpecEditorModal;
