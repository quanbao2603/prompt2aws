/**
 * Lazy-loaded AI Architect execution actions (`runAiProposal`, `commitAiProposal`, `clearChatHistory`).
 */

import { ApiClientError, isAlreadyDecidedProposalError, type AiApiPort } from "../../api/client";
import { cancelError } from "../../api/transport";
import type {
  AiProgressEvent,
  AiProposalDto,
  ChatEntry,
  ChatMessageDto,
  DistillSpecRequest,
  DistillSpecResponse,
  SaveSessionModelInput,
  SessionModelProfile,
  WorkbenchTab
} from "../../api/types";
import type { PreviewDiffSets } from "../../canvas/layoutAdapter";
import type { RunAiProposalInput } from "../ai/useAiArchitect";
import type { SelectedElement } from "../canvas/useCanvasMutations";
import type { CaptureConflictFn } from "../ai/useConflictRecovery";

export const mapChatRowsToEntries = (rows: ChatMessageDto[]): ChatEntry[] =>
  rows.map((m) => {
    const rawMode = (m as { mode?: unknown }).mode;
    const isAsk =
      rawMode === "ask" ||
      m.message_id.includes("ask") ||
      Boolean(m.proposal_id?.includes("ask")) ||
      !m.proposal_id;
    const mode =
      rawMode === "patch" || rawMode === "generate" ? rawMode : isAsk ? "ask" : undefined;
    return {
      id: m.message_id,
      role: m.role === "assistant" ? "assistant" : "user",
      ...(mode ? { mode } : {}),
      provider: m.model_id ?? undefined,
      text: m.content_redacted
    };
  });

export function buildAiPreviewDiff(proposal: AiProposalDto): PreviewDiffSets | undefined {
  if (!proposal.diff) return undefined;
  const d = proposal.diff, s = (arr?: string[]) => new Set(arr ?? []);
  return {
    addedNodes: s(d.added_nodes), updatedNodes: new Set([...(d.updated_nodes ?? []), ...(d.moved_nodes ?? [])]), deletedNodes: s(d.deleted_nodes),
    addedContainers: s(d.added_containers), updatedContainers: s(d.updated_containers), deletedContainers: s(d.deleted_containers),
    addedEdges: s(d.added_edges), updatedEdges: s(d.updated_edges), deletedEdges: s(d.deleted_edges)
  };
}

export interface RunProposalExecArgs {
  api: AiApiPort;
  activeDocId: string;
  selected: SelectedElement | null;
  selectedModelKey: string;
  sessionModels: SessionModelProfile[];
  opts: RunAiProposalInput;
  reqId: string;
  controller: AbortController;
  isCurrentController: () => boolean;
  onClearReqId: () => void;
  onFinish: () => void;
  setLastRunInput: (val: { input: RunAiProposalInput; imageLost: boolean }) => void;
  appendChatEntry: (entry: ChatEntry) => void;
  onProposalReady: (res: AiProposalDto, firstPageId: string, hasPreview: boolean, diffSets?: PreviewDiffSets) => void;
  triggerFit: () => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

export async function execRunAiProposal({
  api, activeDocId, selected, selectedModelKey, sessionModels, opts, reqId,
  controller, isCurrentController, onClearReqId, onFinish, setLastRunInput,
  appendChatEntry, onProposalReady, triggerFit, showInfo, showError
}: RunProposalExecArgs): Promise<boolean> {
  if (opts.mode === "ask" && !activeDocId) {
    showError(new ApiClientError(400, "ACTIVE_DOC_REQUIRED", "Open or generate a document first."));
    onFinish();
    return false;
  }
  try {
    let resolvedProvider = opts.provider;
    let resolvedModel = opts.model;
    let resolvedProfileId = opts.modelProfileId;
    if (!resolvedProfileId && selectedModelKey.startsWith("profile:")) {
      const profile = sessionModels.find((m) => m.id === selectedModelKey.slice("profile:".length));
      if (profile) {
        resolvedProvider = profile.protocol;
        resolvedModel = profile.model_id;
        resolvedProfileId = profile.id;
      }
    }
    const selection =
      (opts.mode === "patch" || opts.mode === "ask") &&
      selected &&
      (selected.type === "node" || selected.type === "container")
        ? selected.type === "node"
          ? { selected_nodes: [selected.id] }
          : { selected_containers: [selected.id] }
        : undefined;
    const assertActive = () => {
      if (controller.signal.aborted || !isCurrentController()) throw cancelError();
    };
    if (opts.mode === "ask") {
      const askRes = await api.askAiQuestion(activeDocId, opts.prompt, {
        pageId: opts.pageId, selection, provider: resolvedProvider, model: resolvedModel,
        model_profile_id: resolvedProfileId, requestId: reqId, stream: true, signal: controller.signal
      });
      assertActive();
      appendChatEntry({ id: `a-${reqId}`, role: "assistant", mode: "ask", provider: askRes.model_id || askRes.provider_id, text: askRes.answer_markdown, ok: true, streaming: false });
      return true;
    }
    const hasValidImg = Boolean(opts.image?.mime_type && opts.image?.base64_data);
    setLastRunInput({
      imageLost: Boolean(opts.image && !hasValidImg),
      input: {
        mode: opts.mode, prompt: opts.prompt, provider: resolvedProvider,
        ...(resolvedModel !== undefined ? { model: resolvedModel } : {}),
        ...(resolvedProfileId !== undefined ? { modelProfileId: resolvedProfileId } : {}),
        ...(opts.pageId !== undefined ? { pageId: opts.pageId } : {}),
        ...(opts.title !== undefined ? { title: opts.title } : {}),
        ...(opts.specMode !== undefined ? { specMode: opts.specMode } : {}),
        ...(opts.maxPages !== undefined ? { maxPages: opts.maxPages } : {}),
        image: hasValidImg ? { mime_type: opts.image!.mime_type, base64_data: opts.image!.base64_data } : null
      }
    });
    const commonReq = { model_profile_id: resolvedProfileId, requestId: reqId, image: opts.image ?? null, signal: controller.signal };
    const res = opts.mode === "generate" || !activeDocId
      ? await api.generateAiArchitecture(opts.prompt, { ...commonReq, provider: resolvedProvider, model: resolvedModel, documentTitle: opts.title, specMode: opts.specMode, maxPages: opts.maxPages })
      : await api.proposeAiEdit(activeDocId, opts.prompt, resolvedProvider, resolvedModel, { ...commonReq, selection });
    assertActive();
    const firstPreviewLayout = res.page_layouts?.[0] ?? res.preview_layout ?? res.layout_preview;
    const layoutHasElements = Boolean(
      firstPreviewLayout &&
        (Object.keys(firstPreviewLayout.nodes ?? {}).length > 0 ||
          Object.keys(firstPreviewLayout.containers ?? {}).length > 0)
    );
    const isReady = res.status === "ready_for_approval" || res.status === "ReadyForApproval";
    const hasPreview = Boolean(isReady && layoutHasElements && res.proposed_document);
    onProposalReady(
      res,
      firstPreviewLayout?.page_id ?? res.proposed_document?.pages?.[0]?.id ?? "",
      hasPreview,
      hasPreview ? buildAiPreviewDiff(res) : undefined
    );
    if (hasPreview) triggerFit();
    showInfo(
      !isReady
        ? `Proposal "${res.proposal_id}" failed validation (${res.status}).`
        : firstPreviewLayout && !layoutHasElements
          ? `Proposal "${res.proposal_id}" empty preview (${res.status}).`
          : `Proposal "${res.proposal_id}" ready (${res.status}).`
    );
    return true;
  } catch (err) {
    if (!isCurrentController()) return false;
    const isCancelled =
      (err instanceof ApiClientError && err.code === "REQUEST_CANCELLED") ||
      (typeof err === "object" && err !== null && "code" in err && (err as { code?: unknown }).code === "REQUEST_CANCELLED") ||
      (controller.signal.aborted && err instanceof Error && err.name === "AbortError");
    if (isCancelled) {
      onClearReqId();
      showInfo("AI request cancelled.");
    } else {
      showError(err);
    }
    return false;
  } finally {
    if (isCurrentController()) onFinish();
  }
}

export async function execApproveAiCommit(args: {
  api: AiApiPort;
  activeDocId: string;
  proposal: AiProposalDto;
  lastRunInput: { input: RunAiProposalInput; imageLost: boolean } | null;
  clearProposal: () => void;
  onCommitted?: () => void;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  setChatHistory: React.Dispatch<React.SetStateAction<ChatEntry[]>>;
  setActiveTab: (tab: WorkbenchTab) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}) {
  const { api, activeDocId, proposal, lastRunInput, clearProposal, onCommitted, refreshAll, setChatHistory, setActiveTab, showInfo, showError, onRevisionConflict } = args;
  const targetId = proposal.document_id ?? proposal.provenance?.document_id ?? activeDocId;
  try {
    const res = await api.commitAiProposal(targetId, proposal);
    clearProposal();
    onCommitted?.();
    await refreshAll(res.document.meta.id);
    if (res.document.meta.id === activeDocId && typeof api.listChatMessages === "function") {
      const rows = await api.listChatMessages(res.document.meta.id).catch(() => []);
      if (rows.length > 0) setChatHistory(mapChatRowsToEntries(rows));
    }
    setActiveTab("canvas");
    showInfo(`Approved & committed AI proposal to "${res.document.meta.title}" (r${res.document.document_revision}).`);
  } catch (err) {
    if (!onRevisionConflict?.(err, { source: "ai_commit", docId: targetId, expectedRevision: proposal.provenance?.base_document_revision, retryAiInput: lastRunInput?.input, imageLostOnRetry: lastRunInput?.imageLost })) {
      showError(isAlreadyDecidedProposalError(err) ? new ApiClientError(err.status, err.code, "Proposal was already committed/decided.") : err);
    }
  }
}

const pickFallbackModelKey = (models: readonly SessionModelProfile[]): string => {
  const ready = models.find((m) => m.has_api_key === true || m.protocol === "ollama");
  return ready ? `profile:${ready.id}` : "";
};

export async function execSaveSessionModel(
  api: AiApiPort, input: SaveSessionModelInput, syncModels: (models: SessionModelProfile[]) => void,
  setSelectedModelKey: React.Dispatch<React.SetStateAction<string>>, showInfo: (msg: string) => void
): Promise<SessionModelProfile> {
  const res = await api.saveSessionModel(input);
  syncModels(res.models);
  if (input.clear_api_key) {
    setSelectedModelKey((p) =>
      p === `profile:${res.model.id}` && !res.model.has_api_key ? pickFallbackModelKey(res.models) : p
    );
    showInfo(`Deleted key for "${res.model.model_id}".`);
  } else {
    if (res.model.has_api_key === true || res.model.protocol === "ollama") setSelectedModelKey(`profile:${res.model.id}`);
    showInfo(`Saved "${res.model.model_id}" (${res.model.storage_mode === "keyring" ? "Keyring" : "RAM"}).`);
  }
  return res.model;
}

export async function execDeleteSessionModel(
  api: AiApiPort, id: string, syncModels: (models: SessionModelProfile[]) => void,
  setSelectedModelKey: React.Dispatch<React.SetStateAction<string>>, showInfo: (msg: string) => void
): Promise<void> {
  const res = await api.deleteSessionModel(id);
  syncModels(res.models);
  setSelectedModelKey((p) => (p === `profile:${id}` ? pickFallbackModelKey(res.models) : p));
  showInfo("Removed custom AI model.");
}

export function execDistillSpec(
  api: AiApiPort,
  req: DistillSpecRequest,
  signal?: AbortSignal
): Promise<DistillSpecResponse> {
  return api.distillSpec(req, signal);
}

export type { AiProgressEvent };
