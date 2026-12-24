import React, { useRef, useState } from "react";

import { IcoAlert, IcoLoader, IcoPlus, IcoSparkles, IcoX } from "../SvgIcon";

import type { AiImageAttachment, SessionModelProfile } from "../../api/types";
import { MAX_IMAGE_BYTES, resolveImageMime, type ResolvedModelTarget } from "./models/providerPresets";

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
  prompt: string;
  attachedImage: AttachedImageState | null;
  sessionModels: SessionModelProfile[];
  resolvedModel: ResolvedModelTarget | null;
  busy: boolean;
  promptInputRef: React.RefObject<HTMLTextAreaElement | null>;
  onPromptChange: (prompt: string) => void;
  onAttachedImageChange: (img: AttachedImageState | null) => void;
  onSelectModelKey: (key: string) => void;
  onOpenSpecEditor?: () => void;
  onSubmit: () => void;
  onCancel?: () => void;
}

export const PromptComposer: React.FC<PromptComposerProps> = ({
  hasActiveDoc,
  prompt,
  attachedImage,
  sessionModels,
  resolvedModel,
  busy,
  promptInputRef,
  onPromptChange,
  onAttachedImageChange,
  onSelectModelKey,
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
    <div className="shrink-0 border-t p2a-bdr p2a-bg-h px-3.5 py-2.5">
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (busy) return;
          setImageError(null);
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

        {attachedImage ? (
          <div className="flex items-center gap-2.5 border-b p2a-bdr-s p2a-bg-s px-3 py-2">
            <img src={attachedImage.previewUrl} alt="Attached architecture diagram preview" className="h-10 w-10 shrink-0 rounded-md border p2a-bdr object-contain" />
            <div className="min-w-0 flex-1">
              <div className="truncate text-xs font-medium p2a-txt">{attachedImage.fileName}</div>
              <div data-testid="ai-image-meta" className="p2a-xs p2a-muted">
                {attachedImage.width && attachedImage.height ? `${attachedImage.width}×${attachedImage.height} · ` : ""}
                {Math.max(1, Math.round(attachedImage.sizeBytes / 1024))} KiB · {attachedImage.attachment.mime_type}
              </div>
            </div>
            <button type="button" aria-label="Clear attached image" onClick={() => { onAttachedImageChange(null); setImageError(null); }} className="rounded-md p-1 p2a-muted p2a-htxt">
              <IcoX className="h-4 w-4" />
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
          ref={promptInputRef} aria-label="AI Prompt" rows={4} value={prompt}
          onChange={(e) => onPromptChange(e.target.value)}
          onPaste={(e) => {
            const items = Array.from(e.clipboardData?.items ?? []);
            const imgItem = items.find((it) => it.type.startsWith("image/"));
            const file = imgItem?.getAsFile();
            if (file) {
              e.preventDefault();
              handleImageFile(file);
            }
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              if (!busy && resolvedModel && (prompt.trim() || attachedImage)) {
                setImageError(null);
                onSubmit();
              }
            }
          }}
          placeholder={
            isDraggingImage
              ? "Drop image..."
              : hasActiveDoc
                ? "Describe a new architecture or changes to this diagram (AI decides automatically)..."
                : "Describe AWS architecture to generate (e.g. Multi-AZ VPC, ALB, ECS, RDS)..."
          }
          className="p2a-chat-input block w-full resize-none bg-transparent px-3.5 pt-3 pb-2 text-sm leading-relaxed p2a-txt focus:outline-none"
        />

        <div className="flex items-center justify-between gap-2 border-t p2a-bdr-s p2a-bg-s px-2.5 py-2">
          <div className="flex min-w-0 flex-1 items-center gap-1.5">
            <div className="relative min-w-0 flex-1">
              <IcoSparkles className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 p2a-muted" style={{ transform: "translateY(-50%)" }} />
              <select aria-label="AI Model" data-testid="ai-model-select" value={resolvedModel?.key ?? ""} onChange={(e) => e.target.value && onSelectModelKey(e.target.value)} className="p2a-input w-full truncate rounded-lg border py-1.5 pr-2 pl-7 text-xs font-medium">
                {sessionModels.map((m) => <option key={m.id} value={`profile:${m.id}`} className="p2a-option">{m.model_id} · {m.provider_preset}</option>)}
                {!resolvedModel ? (
                  <option value="" disabled className="p2a-option">
                    {sessionModels.length === 0 ? "No models — click API Keys" : "Select a model..."}
                  </option>
                ) : null}
              </select>
            </div>
            <button
              type="button"
              aria-label="Upload Diagram Image"
              title="Upload image (or paste)"
              onClick={() => imageInputRef.current?.click()}
              className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border disabled:opacity-40 ${attachedImage ? "p2a-b-aws p2a-acc p2a-aws" : "p2a-input p2a-muted"}`}
            >
              <IcoPlus className="h-4 w-4" />
            </button>
            {onOpenSpecEditor ? (
              <button type="button" data-testid="open-spec-editor-btn" aria-label="Open Long-Spec Editor" onClick={onOpenSpecEditor} className="p2a-input rounded-lg border px-2 py-1.5 text-xs font-semibold p2a-sub">Spec</button>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {busy && onCancel ? (
              <button type="button" data-testid="ai-cancel-btn" onClick={onCancel} className="p2a-btn-danger p2a-ib shrink-0 px-3 py-1.5 text-xs">Stop</button>
            ) : null}
            <button
              type="submit"
              disabled={busy || !resolvedModel || (!prompt.trim() && !attachedImage)}
              className="p2a-btn-amber shrink-0 rounded-lg px-3 py-1.5 text-xs"
            >
              {busy ? <IcoLoader className="h-3.5 w-3.5 animate-spin" /> : <IcoSparkles className="h-3.5 w-3.5" />}
              <span className="sr-only">{hasActiveDoc ? "Propose Semantic Patch" : "Generate Preview"}</span>
              <span aria-hidden="true">{hasActiveDoc ? "Build" : "Generate"}</span>
            </button>
          </div>
        </div>
      </form>
    </div>
  );
};
