import React, { useRef, useState } from "react";
import { AlertTriangle, Cpu, ImagePlus, Loader2, Plus, Sparkles, X } from "lucide-react";

import type { AiImageAttachment, SessionModelProfile } from "../../api/types";
import type { AiMode } from "../../hooks/useAiArchitect";
import type { ResolvedModelTarget } from "../../hooks/useSessionModels";
import { MAX_IMAGE_BYTES, resolveImageMime } from "./providerPresets";

export interface AttachedImageState {
  attachment: AiImageAttachment;
  previewUrl: string;
  fileName: string;
  sizeBytes: number;
  width?: number;
  height?: number;
}

interface PromptComposerProps {
  mode: AiMode;
  title: string;
  prompt: string;
  attachedImage: AttachedImageState | null;
  sessionModels: SessionModelProfile[];
  resolvedModel: ResolvedModelTarget | null;
  showBuiltinMock: boolean;
  showBuiltinOllama: boolean;
  busy: boolean;
  promptInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onTitleChange: (title: string) => void;
  onPromptChange: (prompt: string) => void;
  onAttachedImageChange: (img: AttachedImageState | null) => void;
  onSelectModelKey: (key: string) => void;
  onOpenModels: () => void;
  onSubmit: () => void;
  onCancel?: () => void;
}

export const PromptComposer: React.FC<PromptComposerProps> = ({
  mode,
  title,
  prompt,
  attachedImage,
  sessionModels,
  resolvedModel,
  showBuiltinMock,
  showBuiltinOllama,
  busy,
  promptInputRef,
  onTitleChange,
  onPromptChange,
  onAttachedImageChange,
  onSelectModelKey,
  onOpenModels,
  onSubmit,
  onCancel
}) => {
  const [imageError, setImageError] = useState<string | null>(null);
  const [isDraggingImage, setIsDraggingImage] = useState(false);
  const imageInputRef = useRef<HTMLInputElement | null>(null);

  const handleImageFile = (file: File | null | undefined) => {
    setImageError(null);
    if (!file) return;
    const mime = resolveImageMime(file);
    if (!mime) {
      setImageError("Unsupported format. Use PNG, JPEG, or WebP.");
      return;
    }
    if (file.size > MAX_IMAGE_BYTES) {
      setImageError("Image exceeds 4 MiB limit.");
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const commaIdx = result.indexOf(",");
      const base64 = commaIdx >= 0 ? result.slice(commaIdx + 1) : result;
      if (!base64) {
        setImageError("Failed to read image data.");
        return;
      }
      const initial: AttachedImageState = {
        attachment: { mime_type: mime, base64_data: base64 },
        previewUrl: result,
        fileName: file.name,
        sizeBytes: file.size
      };
      onAttachedImageChange(initial);
      if (typeof Image !== "undefined") {
        const img = new Image();
        img.onload = () => {
          if (img.naturalWidth > 0 && img.naturalHeight > 0) {
            onAttachedImageChange({
              ...initial,
              width: img.naturalWidth,
              height: img.naturalHeight
            });
          }
        };
        img.src = result;
      }
    };
    reader.onerror = () => setImageError("Failed to read image file.");
    reader.readAsDataURL(file);
  };

  return (
    <div className="shrink-0 border-t border-[var(--p2a-border)] bg-[var(--p2a-surface-header)] px-3 pt-2.5 pb-2.5">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          onSubmit();
        }}
        data-testid="ai-image-dropzone"
        onDragOver={(e) => {
          e.preventDefault();
          setIsDraggingImage(true);
        }}
        onDragLeave={() => setIsDraggingImage(false)}
        onDrop={(e) => {
          e.preventDefault();
          setIsDraggingImage(false);
          handleImageFile(e.dataTransfer.files?.[0]);
        }}
        className={`p2a-card overflow-hidden rounded-2xl border transition ${
          isDraggingImage
            ? "border-[#FF9900] bg-[var(--p2a-accent-bg)] ring-2 ring-[#FF9900]/40"
            : "shadow-sm focus-within:border-[#FF9900] focus-within:ring-1 focus-within:ring-[#FF9900]/25"
        }`}
      >
        <input
          ref={imageInputRef}
          type="file"
          accept=".png,.jpg,.jpeg,.webp"
          data-testid="ai-image-input"
          aria-label="Upload Diagram Image file"
          className="hidden"
          onChange={(e) => {
            handleImageFile(e.target.files?.[0]);
            e.target.value = "";
          }}
        />

        {mode === "generate" ? (
          <div className="border-b border-[var(--p2a-border-subtle)] px-3 py-1.5">
            <input
              type="text"
              aria-label="Architecture Title"
              value={title}
              onChange={(e) => onTitleChange(e.target.value)}
              placeholder="Architecture Title"
              className="w-full bg-transparent text-[11px] font-medium text-[var(--p2a-text)] placeholder:text-[var(--p2a-text-muted)] focus:outline-none"
            />
          </div>
        ) : null}

        {attachedImage ? (
          <div className="flex items-center gap-2 border-b border-[var(--p2a-border-subtle)] bg-[var(--p2a-surface-subtle)] px-2.5 py-1.5">
            <img
              src={attachedImage.previewUrl}
              alt="Attached architecture diagram preview"
              className="h-8 w-8 shrink-0 rounded-md border border-[var(--p2a-border)] object-cover"
            />
            <div className="min-w-0 flex-1">
              <div className="truncate text-[11px] font-medium text-[var(--p2a-text)]">
                {attachedImage.fileName}
              </div>
              <div
                data-testid="ai-image-meta"
                className="text-[10px] text-[var(--p2a-text-muted)]"
              >
                {attachedImage.width && attachedImage.height
                  ? `${attachedImage.width}×${attachedImage.height} · `
                  : ""}
                {Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KiB ·{" "}
                {attachedImage.attachment.mime_type}
              </div>
            </div>
            <button
              type="button"
              aria-label="Clear attached image"
              title="Remove image"
              onClick={() => {
                onAttachedImageChange(null);
                setImageError(null);
              }}
              className="rounded-md p-1 text-[var(--p2a-text-muted)] transition hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        ) : null}

        {attachedImage?.width &&
        attachedImage.height &&
        attachedImage.width < 720 &&
        attachedImage.height < 500 ? (
          <p
            data-testid="ai-image-lowres-warning"
            className="p2a-btn-accent flex items-center gap-1.5 border-b px-3 py-1 text-[10px]"
          >
            <AlertTriangle className="h-3 w-3 shrink-0 text-amber-500" />
            <span>
              Low-resolution image ({attachedImage.width}×{attachedImage.height}) — thin arrows
              may be harder to trace; upload a sharper PNG/JPG for best results.
            </span>
          </p>
        ) : null}

        {attachedImage &&
        resolvedModel &&
        (resolvedModel.provider === "ollama" || resolvedModel.provider === "bedrock") ? (
          <p className="p2a-btn-accent border-b px-3 py-1 text-[10px]">
            Vision works best on OpenAI, Gemini, Anthropic Compatible, OpenAI Compatible, or Mock.
          </p>
        ) : null}

        {imageError ? (
          <p className="p2a-badge-danger border-b px-3 py-1 text-[10px] font-medium">
            {imageError}
          </p>
        ) : null}

        <textarea
          ref={promptInputRef}
          aria-label="AI Prompt"
          rows={3}
          value={prompt}
          onChange={(e) => onPromptChange(e.target.value)}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
              e.preventDefault();
              if (!busy) onSubmit();
            }
          }}
          placeholder={
            isDraggingImage
              ? "Drop PNG, JPEG, or WebP diagram image here..."
              : mode === "generate"
                ? "Describe the AWS architecture to generate (or drop a diagram image)..."
                : "Describe AWS architecture changes (or drop a diagram image)..."
          }
          className="block w-full resize-none bg-transparent px-3 pt-2.5 pb-1.5 text-xs leading-relaxed text-[var(--p2a-text)] placeholder:text-[var(--p2a-text-muted)] focus:outline-none"
        />

        <div className="flex items-center justify-between gap-1.5 border-t border-[var(--p2a-border-subtle)] bg-[var(--p2a-surface-subtle)] px-2 py-1.5">
          <div className="flex min-w-0 flex-1 items-center gap-1">
            <div className="relative min-w-0 flex-1">
              <Cpu className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 text-[var(--p2a-text-muted)]" />
              <select
                aria-label="AI Model"
                data-testid="ai-model-select"
                value={resolvedModel?.key ?? ""}
                onChange={(e) => {
                  if (e.target.value) onSelectModelKey(e.target.value);
                }}
                className="p2a-input w-full truncate rounded-lg border py-1 pr-1.5 pl-6 text-[11px] font-medium transition"
              >
                {showBuiltinMock ? (
                  <option value="builtin:mock" className="p2a-option">
                    Mock (Offline)
                  </option>
                ) : null}
                {showBuiltinOllama ? (
                  <option value="builtin:ollama" className="p2a-option">
                    Ollama — llama3.1:8b (Local)
                  </option>
                ) : null}
                {sessionModels.map((m) => (
                  <option key={m.id} value={`profile:${m.id}`} className="p2a-option">
                    {m.model_id} · {m.provider_preset}
                  </option>
                ))}
                {!resolvedModel ? (
                  <option value="" disabled className="p2a-option">
                    No models — click + Models
                  </option>
                ) : null}
              </select>
            </div>

            <button
              type="button"
              data-testid="ai-open-models-btn"
              aria-label="Configure AI Models"
              title="Configure AI Models & Custom API Keys"
              onClick={onOpenModels}
              className="p2a-input inline-flex shrink-0 items-center gap-0.5 rounded-lg border px-1.5 py-1 text-[10px] font-semibold text-[var(--p2a-text-secondary)] transition hover:border-[#FF9900] hover:text-[var(--p2a-text)]"
            >
              <Plus className="h-3 w-3 text-[#FF9900]" />
              <span>Models</span>
            </button>

            <button
              type="button"
              aria-label="Upload Diagram Image"
              title="Upload Diagram Image (PNG/JPG/WebP <= 4 MiB)"
              onClick={() => imageInputRef.current?.click()}
              className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border transition ${
                attachedImage
                  ? "border-[#FF9900] bg-[var(--p2a-accent-bg)] text-[#FF9900]"
                  : "p2a-input text-[var(--p2a-text-muted)] hover:border-[#FF9900] hover:text-[#FF9900]"
              }`}
            >
              <ImagePlus className="h-3.5 w-3.5" />
            </button>
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {busy && onCancel ? (
              <button
                type="button"
                data-testid="ai-cancel-btn"
                onClick={onCancel}
                className="p2a-btn-danger inline-flex shrink-0 items-center justify-center rounded-lg border px-2 py-1 text-[11px] font-semibold transition hover:opacity-90"
              >
                Stop
              </button>
            ) : null}
            <button
              type="submit"
              disabled={busy || !resolvedModel || (!prompt.trim() && !attachedImage)}
              className="inline-flex shrink-0 items-center justify-center gap-1 rounded-lg bg-gradient-to-r from-[#FF9900] to-amber-500 px-2.5 py-1 text-[11px] font-semibold text-slate-950 shadow-xs transition hover:from-amber-400 hover:to-[#FF9900] disabled:cursor-not-allowed disabled:opacity-40"
            >
              {busy ? <Loader2 className="h-3 w-3 animate-spin" /> : <Sparkles className="h-3 w-3" />}
              {mode === "generate" ? (
                <>
                  <span className="sr-only">Generate Preview</span>
                  <span aria-hidden="true">Generate</span>
                </>
              ) : (
                <>
                  <span className="sr-only">Propose Semantic Patch</span>
                  <span aria-hidden="true">Propose</span>
                </>
              )}
            </button>
          </div>
        </div>
      </form>

      <p className="mt-1.5 text-center text-[10px] text-[var(--p2a-text-muted)]">
        Rust-validated · Diff preview before commit · Ctrl+Enter
      </p>
    </div>
  );
};
