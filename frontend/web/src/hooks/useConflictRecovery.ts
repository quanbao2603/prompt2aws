import { useCallback, useState } from "react";

import { isRevisionConflictError } from "../api/client";
import type { RunAiProposalInput } from "./useAiArchitect";

export type ConflictSource = "ai_commit" | "canvas_mutation" | "mcp_commit" | "version_restore" | "page_mutation";

export interface ConflictContext {
  source: ConflictSource;
  docId: string;
  expectedRevision?: number;
  serverMessage: string;
  code: string;
  retryAiInput?: RunAiProposalInput;
  imageLostOnRetry?: boolean;
}

export type CaptureConflictInput = Omit<ConflictContext, "code" | "serverMessage"> & { serverMessage?: string };
export type CaptureConflictFn = (err: unknown, ctx: CaptureConflictInput) => boolean;

function sanitizeRetryAiInput(input?: RunAiProposalInput): { sanitized?: RunAiProposalInput; imageUnavailable: boolean } {
  if (!input) return { sanitized: undefined, imageUnavailable: false };
  const hasValidImage = Boolean(input.image?.mime_type && input.image?.base64_data);
  const imageUnavailable = Boolean(input.image && !hasValidImage);
  return {
    imageUnavailable,
    sanitized: {
      mode: input.mode,
      prompt: input.prompt,
      provider: input.provider,
      ...(input.model !== undefined ? { model: input.model } : {}),
      ...(input.modelProfileId !== undefined ? { modelProfileId: input.modelProfileId } : {}),
      ...(input.pageId !== undefined ? { pageId: input.pageId } : {}),
      ...(input.title !== undefined ? { title: input.title } : {}),
      ...(input.specMode !== undefined ? { specMode: input.specMode } : {}),
      ...(input.maxPages !== undefined ? { maxPages: input.maxPages } : {}),
      image: hasValidImage ? { mime_type: input.image!.mime_type, base64_data: input.image!.base64_data } : null
    }
  };
}

export interface UseConflictRecoveryOptions {
  refreshAll: (preferredDocId?: string) => Promise<void>;
  clearStalePreviews: () => void;
  rerunAiProposal: (input: RunAiProposalInput) => Promise<void>;
}

export function useConflictRecovery({ refreshAll, clearStalePreviews, rerunAiProposal }: UseConflictRecoveryOptions) {
  const [conflict, setConflict] = useState<ConflictContext | null>(null);
  const [resolving, setResolving] = useState(false);

  const captureConflict = useCallback<CaptureConflictFn>((err, ctx) => {
    if (!isRevisionConflictError(err)) return false;
    const { sanitized, imageUnavailable } = sanitizeRetryAiInput(ctx.retryAiInput);
    setConflict({
      source: ctx.source,
      docId: ctx.docId,
      expectedRevision: ctx.expectedRevision,
      serverMessage: ctx.serverMessage ?? err.message,
      code: err.code,
      retryAiInput: sanitized,
      imageLostOnRetry: Boolean(ctx.imageLostOnRetry || imageUnavailable)
    });
    return true;
  }, []);

  const clearConflict = useCallback(() => setConflict(null), []);

  const reloadLatest = useCallback(async () => {
    if (!conflict || resolving) return;
    const targetDocId = conflict.docId || undefined;
    setResolving(true);
    try {
      await refreshAll(targetDocId);
      clearStalePreviews();
      setConflict(null);
    } finally {
      setResolving(false);
    }
  }, [conflict, resolving, refreshAll, clearStalePreviews]);

  const reloadAndRerunAi = useCallback(async () => {
    if (!conflict || resolving || conflict.source !== "ai_commit" || !conflict.retryAiInput) return;
    const targetDocId = conflict.docId || undefined;
    const retryInput = conflict.retryAiInput;
    setResolving(true);
    try {
      await refreshAll(targetDocId);
      clearStalePreviews();
      setConflict(null);
      await rerunAiProposal(retryInput);
    } finally {
      setResolving(false);
    }
  }, [conflict, resolving, refreshAll, clearStalePreviews, rerunAiProposal]);

  return { conflict, resolving, captureConflict, clearConflict, reloadLatest, reloadAndRerunAi };
}
