import React, { useMemo, useRef, useState } from "react";
import type { DistillMode, DistillSpecResponse, LongSpecMode } from "../../api/types";
import { ModalShell } from "../modals/ModalShell";
import { DismissBtn } from "../shell/DismissibleBanner";
import { IcoAlert, IcoDownload, IcoLoader, IcoSparkles, IcoUndo } from "../SvgIcon";
import { SPEC_TEMPLATES } from "./specTemplates";

export const MAX_SPEC_BYTES = 1_048_576;
export const MAX_SPEC_CHARS = 200_000;
const INP = "p2a-input rounded border px-2 py-1 text-xs";

interface DistillStats {
  inputChars: number;
  outputChars: number;
  mode: DistillMode;
  detectedServices: string[];
  redactions: number;
}

export interface SpecEditorModalProps {
  open: boolean;
  initialTitle: string;
  initialPrompt: string;
  busy: boolean;
  hasModel: boolean;
  modelLabel?: string;
  onClose: () => void;
  onSubmit: (opts: { title: string; prompt: string; specMode: LongSpecMode; maxPages: number }) => void;
  onDistillSpec?: (req: { prompt: string }) => Promise<DistillSpecResponse>;
  onCancel?: () => void;
  onCancelDistill?: () => void;
}

export const SpecEditorModal: React.FC<SpecEditorModalProps> = ({
  open, initialTitle, initialPrompt, busy, hasModel, modelLabel,
  onClose, onSubmit, onDistillSpec, onCancel, onCancelDistill
}) => {
  const [title, setTitle] = useState(initialTitle || "Long-Spec AWS Architecture");
  const [text, setText] = useState(initialPrompt);
  const [specMode, setSpecMode] = useState<LongSpecMode>("auto");
  const [maxPages, setMaxPages] = useState(4);
  const [selectedTemplateId, setSelectedTemplateId] = useState("");
  const [rawBackup, setRawBackup] = useState<string | null>(null);
  const [distillStats, setDistillStats] = useState<DistillStats | null>(null);
  const [distilling, setDistilling] = useState(false);
  const [distillError, setDistillError] = useState<string | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const fileRef = useRef<HTMLInputElement | null>(null);
  const distillSeqRef = useRef(0);

  const m = useMemo(() => {
    const chars = text.length;
    const bytes = new TextEncoder().encode(text).length;
    return { chars, bytes, tok: Math.ceil(bytes / 4), sec: (text.match(/^#{1,4}\s+\S/gm) ?? []).length };
  }, [text]);

  if (!open) return null;
  const overBytes = m.bytes > MAX_SPEC_BYTES;
  const overLimit = overBytes || m.chars > MAX_SPEC_CHARS;

  const resetDistill = (tplId = "", backup: string | null = null) => {
    distillSeqRef.current += 1;
    setSelectedTemplateId(tplId);
    setRawBackup(backup);
    setDistillStats(null);
    setDistillError(null);
    setFileError(null);
  };

  const handleTemplateChange = (templateId: string) => {
    const tpl = SPEC_TEMPLATES.find((t) => t.id === templateId);
    if (!tpl) return setSelectedTemplateId(templateId);
    resetDistill(templateId);
    setTitle(tpl.title);
    setText(tpl.prompt);
  };

  const handleSpecFile = (file: File | null | undefined) => {
    setFileError(null); setDistillError(null);
    if (!file) return;
    if (!/\.(md|txt)$/i.test(file.name)) return setFileError("Use .md or .txt.");
    if (file.size > MAX_SPEC_BYTES) return setFileError("Exceeds 1 MiB.");
    const r = new FileReader();
    r.onload = () => {
      if (!(r.result instanceof ArrayBuffer)) return setFileError("Read error.");
      try {
        const s = new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array(r.result));
        if (s.length > MAX_SPEC_CHARS) return setFileError("Exceeds 200K chars.");
        resetDistill();
        setText(s);
      } catch { setFileError("Invalid UTF-8."); }
    };
    r.onerror = () => setFileError("Read error.");
    r.readAsArrayBuffer(file);
  };

  const handleDistill = async () => {
    if (!onDistillSpec || busy || distilling || !hasModel || !text.trim() || overLimit) return;
    const seq = ++distillSeqRef.current;
    const preDistillText = text;
    setDistilling(true);
    setDistillError(null);
    setFileError(null);
    try {
      const resp = await onDistillSpec({ prompt: preDistillText });
      if (distillSeqRef.current !== seq) return;
      if (!resp.brief_markdown?.trim()) {
        setDistillError("Distiller returned an empty brief.");
        return;
      }
      setRawBackup((prev) => prev ?? preDistillText);
      setText(resp.brief_markdown);
      setSelectedTemplateId("");
      setDistillStats({
        inputChars: resp.input_chars,
        outputChars: resp.output_chars,
        mode: resp.mode,
        detectedServices: resp.detected_services ?? [],
        redactions: resp.prompt_redactions ?? 0
      });
    } catch (err) {
      if (distillSeqRef.current !== seq) return;
      setDistillError(err instanceof Error ? err.message : String(err));
    } finally {
      if (distillSeqRef.current === seq) setDistilling(false);
    }
  };

  const handleRevert = () => {
    if (rawBackup === null) return;
    distillSeqRef.current += 1;
    setText(rawBackup);
    setRawBackup(null);
    setDistillStats(null);
    setDistillError(null);
    setSelectedTemplateId("");
  };

  return (
    <ModalShell
      open={open}
      onClose={onClose}
      ariaLabel="Long-Spec Editor"
      closeLabel="Close Spec Editor"
      testId="spec-editor-modal"
      title="Long-Spec PRD Editor"
      subtitle={`.md/.txt · ≤200K chars / 1 MiB${modelLabel ? ` · ${modelLabel}` : ""}`}
      drawer
      footer={
        <>
          {(busy && onCancel) || distilling ? (
            <button
              type="button"
              data-testid="spec-cancel-btn"
              onClick={() => {
                if (distilling) {
                  distillSeqRef.current += 1;
                  setDistilling(false);
                  onCancelDistill?.();
                } else {
                  onCancel?.();
                }
              }}
              className="p2a-btn-danger rounded-lg border px-3 py-1.5 text-xs font-semibold"
            >
              Stop
            </button>
          ) : null}
          <button
            type="button"
            data-testid="spec-distill-btn"
            disabled={busy || distilling || !hasModel || !onDistillSpec || !text.trim() || overLimit}
            onClick={() => void handleDistill()}
            className="p2a-input inline-flex items-center gap-1.5 rounded-lg border px-3 py-1.5 text-xs font-semibold disabled:opacity-40"
          >
            {distilling ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoSparkles className="h-3.5 w-3.5 p2a-aws" />}
            {distilling ? "Distilling..." : "Distill to Brief"}
          </button>
          <button
            type="button"
            data-testid="spec-submit-btn"
            disabled={busy || distilling || !hasModel || !text.trim() || overLimit}
            onClick={() => {
              onSubmit({ title: title.trim() || "Long-Spec AWS Architecture", prompt: text, specMode, maxPages });
              onClose();
            }}
            className="inline-flex items-center gap-1.5 rounded-lg p2a-bg-aws px-3 py-1.5 text-xs font-semibold disabled:opacity-40"
          >
            <IcoSparkles className="h-3.5 w-3.5" /> Generate Preview
          </button>
        </>
      }
    >
      <div className="flex flex-wrap items-center gap-1.5 border-b p2a-bdr p2a-bg-s px-4 py-2 text-xs">
        <input aria-label="Spec Architecture Title" value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Title" className={`${INP} min-w-36 flex-1`} />
        <select aria-label="Starter Template" data-testid="spec-template-select" value={selectedTemplateId} disabled={busy || distilling} onChange={(e) => handleTemplateChange(e.target.value)} className={`${INP} disabled:opacity-40`}>
          <option value="" className="p2a-option">Starter template…</option>
          {SPEC_TEMPLATES.map((t) => (
            <option key={t.id} value={t.id} className="p2a-option">{t.label}</option>
          ))}
        </select>
        <select aria-label="Spec Mode" data-testid="spec-mode-select" value={specMode} onChange={(e) => setSpecMode(e.target.value as LongSpecMode)} className={INP}>
          {[["auto", "Auto"], ["standard", "Standard"], ["single_page", "Single Page"], ["multi_page", "Multi-Page"]].map(([v, l]) => (
            <option key={v} value={v} className="p2a-option">{l}</option>
          ))}
        </select>
        <select aria-label="Max Pages" data-testid="spec-max-pages-select" value={maxPages} disabled={specMode === "standard" || specMode === "single_page"} onChange={(e) => setMaxPages(Number(e.target.value))} className={`${INP} disabled:opacity-40`}>
          {[1, 2, 3, 4].map((n) => <option key={n} value={n} className="p2a-option">{n}p</option>)}
        </select>
        <input ref={fileRef} type="file" accept=".md,.txt" data-testid="spec-file-input" className="hidden" onChange={(e) => { handleSpecFile(e.target.files?.[0]); e.target.value = ""; }} />
        <button type="button" onClick={() => fileRef.current?.click()} className={`${INP} inline-flex items-center gap-1`}><IcoDownload className="h-3.5 w-3.5" style={{ transform: "rotate(180deg)" }} /> .md/.txt</button>
      </div>
      <div onDragOver={(e) => e.preventDefault()} onDrop={(e) => { e.preventDefault(); handleSpecFile(e.dataTransfer.files?.[0]); }} className="flex flex-col p-3">
        <textarea aria-label="Long-Spec Markdown Input" data-testid="spec-textarea" rows={12} value={text} onChange={(e) => { setText(e.target.value); setFileError(null); setDistillError(null); }} placeholder="Paste Markdown PRD or drop .md/.txt..." className="p2a-input w-full resize-none rounded-xl border p-3 font-mono text-xs" />
        <div data-testid="spec-counters" className="mt-2 flex flex-wrap items-center justify-between gap-2 p2a-sm p2a-muted">
          <span>{m.chars}/{MAX_SPEC_CHARS} chars · {m.bytes}/{MAX_SPEC_BYTES} B · ~{m.tok} tok · {m.sec} sections</span>
          {(m.chars > 2_000 || m.bytes > 8_192) && !overLimit ? <span data-testid="spec-long-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 p2a-xs font-semibold">Long-spec mode</span> : null}
        </div>
        {distillStats && rawBackup !== null ? (
          <div className="mt-2 flex flex-wrap items-center justify-between gap-2 rounded-lg border p2a-bdr p2a-bg-s px-2.5 py-1.5 text-xs">
            <span data-testid="spec-distill-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 p2a-xs font-semibold">
              {distillStats.inputChars.toLocaleString("en-US")} → {distillStats.outputChars.toLocaleString("en-US")} chars · {distillStats.mode}
              {distillStats.detectedServices.length > 0 ? ` · ${distillStats.detectedServices.length} svc` : ""}
              {distillStats.redactions > 0 ? ` · ${distillStats.redactions} redacted` : ""}
            </span>
            <button
              type="button"
              data-testid="spec-revert-btn"
              disabled={busy || distilling}
              onClick={handleRevert}
              className="p2a-input inline-flex items-center gap-1 rounded border px-2 py-0.5 p2a-xs font-semibold disabled:opacity-40"
            >
              <IcoUndo className="h-3 w-3" /> Revert Original
            </button>
          </div>
        ) : null}
        {fileError || overLimit || distillError ? (
          <div data-testid="spec-admission-error" className="p2a-badge-danger mt-2 flex items-start justify-between gap-1.5 rounded-lg border px-3 py-1.5 text-xs">
            <span className="flex min-w-0 items-start gap-1.5">
              <IcoAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{fileError ?? distillError ?? (overBytes ? `Exceeds 1 MiB (${m.bytes} B).` : `Exceeds 200K chars (${m.chars}).`)}</span>
            </span>
            {fileError || distillError ? (
              <DismissBtn onClick={() => { setFileError(null); setDistillError(null); }} label="Dismiss error" />
            ) : null}
          </div>
        ) : null}
      </div>
    </ModalShell>
  );
};

export default SpecEditorModal;
