import React, { useMemo, useRef, useState } from "react";
import type { LongSpecMode } from "../../api/types";
import { ModalShell } from "../ModalShell";
import { IcoAlert, IcoDownload, IcoSparkles } from "../SvgIcon";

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
    <ModalShell
      open={open}
      onClose={onClose}
      ariaLabel="Long-Spec Editor"
      closeLabel="Close Spec Editor"
      testId="spec-editor-modal"
      title="Long-Spec PRD Editor"
      subtitle=".md/.txt · ≤200K chars / 1 MiB"
      drawer
      footer={
        <>
          {busy && onCancel ? <button type="button" data-testid="spec-cancel-btn" onClick={onCancel} className="p2a-btn-danger rounded-lg border px-3 py-1.5 text-xs font-semibold">Stop</button> : null}
          <button type="button" data-testid="spec-submit-btn" disabled={busy || !hasModel || !text.trim() || overLimit} onClick={() => { onSubmit({ title: title.trim() || "Long-Spec AWS Architecture", prompt: text, specMode, maxPages }); onClose(); }} className="inline-flex items-center gap-1.5 rounded-lg p2a-bg-aws px-3 py-1.5 text-xs font-semibold disabled:opacity-40">
            <IcoSparkles className="h-3.5 w-3.5" /> Generate Preview
          </button>
        </>
      }
    >
      <div className="flex flex-wrap items-center gap-1.5 border-b p2a-bdr p2a-bg-s px-4 py-2 text-xs">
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
        <button type="button" onClick={() => fileRef.current?.click()} className={`${INP} inline-flex items-center gap-1`}><IcoDownload className="h-3.5 w-3.5 rotate-180" /> .md/.txt</button>
      </div>
      <div onDragOver={(e) => e.preventDefault()} onDrop={(e) => { e.preventDefault(); handleSpecFile(e.dataTransfer.files?.[0]); }} className="flex flex-col p-3">
        <textarea aria-label="Long-Spec Markdown Input" data-testid="spec-textarea" rows={12} value={text} onChange={(e) => { setText(e.target.value); setFileError(null); }} placeholder="Paste Markdown PRD or drop .md/.txt..." className="p2a-input w-full resize-none rounded-xl border p-3 font-mono text-xs" />
        <div data-testid="spec-counters" className="mt-2 flex flex-wrap items-center justify-between gap-2 p2a-sm p2a-muted">
          <span>{m.chars}/{MAX_SPEC_CHARS} chars · {m.bytes}/{MAX_SPEC_BYTES} B · ~{m.tok} tok · {m.sec} sections</span>
          {(m.chars > 2_000 || m.bytes > 8_192) && !overLimit ? <span data-testid="spec-long-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 p2a-xs font-semibold">Long-spec mode</span> : null}
        </div>
        {fileError || overLimit ? (
          <div data-testid="spec-admission-error" className="p2a-badge-danger mt-2 flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs">
            <IcoAlert className="h-3.5 w-3.5 shrink-0" />
            <span>{fileError ?? (overBytes ? `Exceeds 1 MiB (${m.bytes} B).` : `Exceeds 200K chars (${m.chars}).`)}</span>
          </div>
        ) : null}
      </div>
    </ModalShell>
  );
};

export default SpecEditorModal;
