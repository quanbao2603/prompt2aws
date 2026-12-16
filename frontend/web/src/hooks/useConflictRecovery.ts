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

export interface UseConflictRecoveryOptions {
  refreshAll: (preferredDocId?: string) => Promise<void>;
  clearStalePreviews: () => void;
  rerunAiProposal: (input: RunAiProposalInput) => Promise<boolean | void>;
}

function sanitizeRetryAiInput(raw?: RunAiProposalInput): { retryAiInput?: RunAiProposalInput; imageUnavailable: boolean } {
  if (!raw) return { retryAiInput: undefined, imageUnavailable: false };
  const hasValidImage = Boolean(raw.image?.mime_type && raw.image?.base64_data);
  const imageUnavailable = Boolean(raw.image && !hasValidImage);
  return {
    imageUnavailable,
    retryAiInput: {
      mode: raw.mode,
      prompt: raw.prompt,
      provider: raw.provider,
      ...(raw.model !== undefined ? { model: raw.model } : {}),
      ...(raw.modelProfileId !== undefined ? { modelProfileId: raw.modelProfileId } : {}),
      ...(raw.pageId !== undefined ? { pageId: raw.pageId } : {}),
      ...(raw.title !== undefined ? { title: raw.title } : {}),
      ...(raw.specMode !== undefined ? { specMode: raw.specMode } : {}),
      ...(raw.maxPages !== undefined ? { maxPages: raw.maxPages } : {}),
      image: hasValidImage && raw.image ? { mime_type: raw.image.mime_type, base64_data: raw.image.base64_data } : null
    }
  };
}

export function useConflictState() {
  const [conflict, setConflict] = useState<ConflictContext | null>(null);
  const [resolving, setResolving] = useState(false);

  const captureConflict = useCallback<CaptureConflictFn>((err, ctx) => {
    if (!isRevisionConflictError(err)) return false;
    const sanitized = sanitizeRetryAiInput(ctx.retryAiInput);
    setConflict({
      source: ctx.source, docId: ctx.docId, expectedRevision: ctx.expectedRevision,
      serverMessage: ctx.serverMessage ?? err.message, code: err.code,
      retryAiInput: sanitized.retryAiInput,
      imageLostOnRetry: Boolean(ctx.imageLostOnRetry || sanitized.imageUnavailable)
    });
    return true;
  }, []);

  const clearConflict = useCallback(() => setConflict(null), []);

  return { conflict, resolving, setResolving, captureConflict, clearConflict };
}

export type ConflictStateHandle = ReturnType<typeof useConflictState>;

export function useConflictResolution(
  state: ConflictStateHandle,
  { refreshAll, clearStalePreviews, rerunAiProposal }: UseConflictRecoveryOptions
) {
  const { conflict, resolving, setResolving, captureConflict, clearConflict } = state;

  const resolve = useCallback(
    async (rerun: boolean) => {
      if (!conflict || resolving || (rerun && (conflict.source !== "ai_commit" || !conflict.retryAiInput))) return;
      const { execResolveConflict } = await import("./documentMutationActions");
      await execResolveConflict({
        conflict,
        rerun,
        setResolving,
        refreshAll,
        clearStalePreviews,
        setConflict: () => clearConflict(),
        rerunAiProposal: async (input) => {
          await rerunAiProposal(input);
        }
      });
    },
    [conflict, resolving, setResolving, refreshAll, clearStalePreviews, clearConflict, rerunAiProposal]
  );

  const reloadLatest = useCallback(() => resolve(false), [resolve]);
  const reloadAndRerunAi = useCallback(() => resolve(true), [resolve]);

  return { conflict, resolving, captureConflict, clearConflict, reloadLatest, reloadAndRerunAi };
}

export function useConflictRecovery(opts: UseConflictRecoveryOptions) {
  return useConflictResolution(useConflictState(), opts);
}
