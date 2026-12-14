import React, { useRef, useState } from "react";

import { IcoAlert, IcoLoader, IcoPlus, IcoSparkles, IcoX } from "../SvgIcon";

import type { AiImageAttachment, SessionModelProfile } from "../../api/types";
import type { AiMode } from "../../hooks/useAiArchitect";
import { MAX_IMAGE_BYTES, resolveImageMime, type ResolvedModelTarget } from "./providerPresets";

export interface AttachedImageState {
  attachment: AiImageAttachment;
  previewUrl: string;
  fileName: string;
  sizeBytes: number;
  width?: number;
  height?: number;
}

interface PromptComposerProps {
  hasActiveDoc: boolean;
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
  onOpenSpecEditor?: () => void;
  onSubmit: () => void;
  onCancel?: () => void;
}

export const PromptComposer: React.FC<PromptComposerProps> = ({
  hasActiveDoc,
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
  onOpenSpecEditor,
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
    if (!mime) return setImageError("Use PNG, JPEG, or WebP.");
    if (file.size > MAX_IMAGE_BYTES) return setImageError("Image exceeds 4 MiB.");
    const reader = new FileReader();
    reader.onload = () => {
      const result = typeof reader.result === "string" ? reader.result : "";
      const idx = result.indexOf(",");
      const base64 = idx >= 0 ? result.slice(idx + 1) : result;
      if (!base64) return setImageError("Failed to read image.");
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
            onAttachedImageChange({ ...initial, width: img.naturalWidth, height: img.naturalHeight });
          }
        };
        img.src = result;
      }
    };
    reader.onerror = () => setImageError("Failed to read image.");
    reader.readAsDataURL(file);
  };

  return (
    <div className="shrink-0 border-t p2a-bdr p2a-bg-h px-3 py-2">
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
        className={`p2a-card overflow-hidden rounded-lg border ${
          isDraggingImage
            ? "p2a-b-aws p2a-acc p2a-qc-hit"
            : "p2a-bdr"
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
          <div className="border-b p2a-bdr-s px-3 py-1.5">
            <input
              type="text"
              aria-label="Architecture Title"
              value={title}
              onChange={(e) => onTitleChange(e.target.value)}
              placeholder="Architecture Title"
              className="w-full bg-transparent p2a-sm font-medium p2a-txt focus:outline-none"
            />
          </div>
        ) : null}

        {attachedImage ? (
          <div className="flex items-center gap-2 border-b p2a-bdr-s p2a-bg-s px-2.5 py-1.5">
            <img src={attachedImage.previewUrl} alt="Attached architecture diagram preview" className="h-8 w-8 shrink-0 rounded-md border p2a-bdr object-contain" />
            <div className="min-w-0 flex-1">
              <div className="truncate p2a-sm font-medium p2a-txt">{attachedImage.fileName}</div>
              <div data-testid="ai-image-meta" className="p2a-xs p2a-muted">
                {attachedImage.width && attachedImage.height ? `${attachedImage.width}×${attachedImage.height} · ` : ""}
                {Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KiB · {attachedImage.attachment.mime_type}
              </div>
            </div>
            <button type="button" aria-label="Clear attached image" onClick={() => { onAttachedImageChange(null); setImageError(null); }} className="rounded-md p-1 p2a-muted p2a-htxt">
              <IcoX className="h-3.5 w-3.5" />
            </button>
          </div>
        ) : null}

        {attachedImage?.width && attachedImage.height && attachedImage.width < 720 && attachedImage.height < 500 ? (
          <p data-testid="ai-image-lowres-warning" className="p2a-btn-accent flex items-center gap-1 border-b px-3 py-1 p2a-xs">
            <IcoAlert className="h-3 w-3 shrink-0 p2a-twarn" />
            <span>Low-resolution image ({attachedImage.width}×{attachedImage.height}) — arrows harder to trace.</span>
          </p>
        ) : null}

        {attachedImage && resolvedModel && (resolvedModel.provider === "ollama" || resolvedModel.provider === "bedrock") ? (
          <p className="p2a-btn-accent border-b px-3 py-1 p2a-xs">Use OpenAI, Gemini, or Anthropic for vision.</p>
        ) : null}

        {imageError ? <p className="p2a-badge-danger border-b px-3 py-1 p2a-xs font-medium">{imageError}</p> : null}

        <textarea
          ref={promptInputRef} aria-label="AI Prompt" rows={3} value={prompt}
          onChange={(e) => onPromptChange(e.target.value)}
          onPaste={(e) => {
            if (mode === "ask") return;
            const items = Array.from(e.clipboardData?.items ?? []);
            const imgItem = items.find((it) => it.type.startsWith("image/"));
            const file = imgItem?.getAsFile();
            if (file) {
              e.preventDefault();
              handleImageFile(file);
            }
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
              e.preventDefault();
              if (!busy && !(mode === "ask" && !hasActiveDoc)) onSubmit();
            }
          }}
          placeholder={
            isDraggingImage ? "Drop image..."
              : mode === "generate" ? "Describe AWS architecture (e.g. Multi-AZ VPC, ALB, ECS, RDS)..."
                : mode === "ask" ? (hasActiveDoc ? "Ask about architecture..." : "Open a document...")
                  : "Describe changes (e.g. Add CloudFront in front of ALB)..."
          }
          className="block w-full resize-none bg-transparent px-3 pt-2.5 pb-1.5 text-xs p2a-txt focus:outline-none"
        />

        <div className="flex items-center justify-between gap-1.5 border-t p2a-bdr-s p2a-bg-s px-2 py-1.5">
          <div className="flex min-w-0 flex-1 items-center gap-1">
            <div className="relative min-w-0 flex-1">
              <IcoSparkles className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 p2a-muted" style={{ transform: "translateY(-50%)" }} />
              <select aria-label="AI Model" data-testid="ai-model-select" value={resolvedModel?.key ?? ""} onChange={(e) => e.target.value && onSelectModelKey(e.target.value)} className="p2a-input w-full truncate rounded-lg border py-1 pr-1.5 pl-6 p2a-sm font-medium">
                {showBuiltinMock ? <option value="builtin:mock" className="p2a-option">Mock (Offline)</option> : null}
                {showBuiltinOllama ? <option value="builtin:ollama" className="p2a-option">Ollama — llama3.1:8b</option> : null}
                {sessionModels.map((m) => <option key={m.id} value={`profile:${m.id}`} className="p2a-option">{m.model_id} · {m.provider_preset}</option>)}
                {!resolvedModel ? <option value="" disabled className="p2a-option">No models — click + Models</option> : null}
              </select>
            </div>
            <button type="button" data-testid="ai-open-models-btn" aria-label="Configure AI Models" onClick={onOpenModels} className="p2a-input inline-flex shrink-0 items-center gap-0.5 rounded-lg border px-1.5 py-1 p2a-xs font-semibold p2a-sub">
              <IcoPlus className="h-3 w-3 p2a-aws" /><span>Models</span>
            </button>
            <button
              type="button"
              aria-label="Upload Diagram Image"
              disabled={mode === "ask"}
              title={mode === "ask" ? "Supported in Patch and Generate" : "Upload image (or paste)"}
              onClick={() => imageInputRef.current?.click()}
              className={`flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border disabled:opacity-40 ${attachedImage ? "p2a-b-aws p2a-acc p2a-aws" : "p2a-input p2a-muted"}`}
            >
              <IcoPlus className="h-3.5 w-3.5" />
            </button>
            {mode === "generate" && onOpenSpecEditor ? (
              <button type="button" data-testid="open-spec-editor-btn" aria-label="Open Long-Spec Editor" onClick={onOpenSpecEditor} className="p2a-input rounded-lg border px-1.5 py-1 p2a-xs font-semibold p2a-sub">Spec</button>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1">
            {busy && onCancel ? (
              <button type="button" data-testid="ai-cancel-btn" onClick={onCancel} className="p2a-btn-danger p2a-ib shrink-0 px-2 py-1 p2a-sm">Stop</button>
            ) : null}
            <button
              type="submit"
              disabled={busy || !resolvedModel || (mode === "ask" && !hasActiveDoc) || (!prompt.trim() && (mode === "ask" || !attachedImage))}
              className="p2a-btn-amber shrink-0 rounded-lg py-1 p2a-sm"
            >
              {busy ? <IcoLoader className="h-3 w-3 animate-spin" /> : <IcoSparkles className="h-3 w-3" />}
              <span className="sr-only">{mode === "generate" ? "Generate Preview" : mode === "ask" ? "Ask AI Question" : "Propose Semantic Patch"}</span>
              <span aria-hidden="true">{mode === "generate" ? "Generate" : mode === "ask" ? "Ask" : "Propose"}</span>
            </button>
          </div>
        </div>
      </form>
      <p className="mt-1.5 text-center p2a-xs p2a-muted">Rust-validated · Ctrl+Enter</p>
    </div>
  );
};
