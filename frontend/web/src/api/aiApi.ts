/**
 * AI Architect proposal/generate/commit and RAM-only session model profile API port.
 */

import { AI_REQUEST_TIMEOUT_MS, docUrl, postJson, SIMULATION_TIMEOUT_MS, type TransportPort } from "./transport";
import type {
  AiImageAttachment,
  AiProposalDto,
  AiSelectionPayload,
  ArchitectureDocument,
  AskAiResponse,
  ByokTestResult,
  ChatMessageDto,
  DistillSpecRequest,
  DistillSpecResponse,
  LongSpecMode,
  ModelProtocol,
  SaveSessionModelInput,
  SessionByokStatus,
  SessionModelProfile,
  TestSessionModelInput,
  VersionSummary
} from "./types";

export interface ProposeAiEditOptions {
  requestId?: string;
  selection?: AiSelectionPayload;
  image?: AiImageAttachment | null;
  model_profile_id?: string;
  signal?: AbortSignal;
}

export interface GenerateAiArchitectureOptions {
  provider?: string;
  model?: string;
  model_profile_id?: string;
  documentId?: string;
  documentTitle?: string;
  specMode?: LongSpecMode;
  maxPages?: number;
  requestId?: string;
  image?: AiImageAttachment | null;
  signal?: AbortSignal;
}

export interface AskAiQuestionOptions {
  pageId?: string | null;
  selection?: AiSelectionPayload;
  provider?: string;
  model?: string;
  model_profile_id?: string;
  requestId?: string;
  signal?: AbortSignal;
}

export interface AiApiPort {
  proposeAiEdit(
    docId: string,
    prompt: string,
    provider?: string,
    model?: string,
    opts?: ProposeAiEditOptions
  ): Promise<AiProposalDto>;
  generateAiArchitecture(
    prompt: string,
    options?: GenerateAiArchitectureOptions
  ): Promise<AiProposalDto>;
  askAiQuestion(
    docId: string,
    question: string,
    opts?: AskAiQuestionOptions
  ): Promise<AskAiResponse>;
  distillSpec(req: DistillSpecRequest, signal?: AbortSignal): Promise<DistillSpecResponse>;
  commitAiProposal(
    docId: string,
    proposal: AiProposalDto
  ): Promise<{ document: ArchitectureDocument; version: VersionSummary }>;
  listSessionModels(): Promise<SessionModelProfile[]>;
  saveSessionModel(
    input: SaveSessionModelInput
  ): Promise<{ model: SessionModelProfile; models: SessionModelProfile[] }>;
  deleteSessionModel(
    id: string
  ): Promise<{ deleted_id: string; models: SessionModelProfile[] }>;
  testSessionModel(input: TestSessionModelInput): Promise<ByokTestResult>;
  getSessionByokStatus(): Promise<SessionByokStatus>;
  setSessionByok(
    provider: string,
    apiKey: string | null,
    baseUrl?: string | null
  ): Promise<SessionByokStatus>;
  deleteSessionByok(provider: string): Promise<SessionByokStatus>;
  listChatMessages(docId: string, limit?: number): Promise<ChatMessageDto[]>;
  clearChatMessages(docId: string): Promise<{ document_id: string; cleared: number }>;
}

function normalizeProposal(raw: AiProposalDto): AiProposalDto {
  const previewLayout = raw.preview_layout ?? raw.layout_preview ?? null;
  const diff = raw.diff
    ? { ...raw.diff, summary: raw.diff.summary ?? raw.diff.patch_summary }
    : raw.diff;
  return {
    ...raw,
    ...(previewLayout !== null ? { preview_layout: previewLayout } : {}),
    ...(diff !== undefined ? { diff } : {})
  };
}

export function createAiApi(transport: TransportPort): AiApiPort {
  const postAi = <T>(path: string, payload: Record<string, unknown>, signal?: AbortSignal, timeoutMs = AI_REQUEST_TIMEOUT_MS): Promise<T> =>
    postJson<T>(transport, path, payload, { timeoutMs, ...(signal ? { signal } : {}) });
  const runAi = async (path: string, payload: Record<string, unknown>, signal?: AbortSignal): Promise<AiProposalDto> =>
    normalizeProposal(await postAi<AiProposalDto>(path, payload, signal));
  const optMeta = (o?: { model_profile_id?: string; requestId?: string; image?: AiImageAttachment | null }) => ({
    ...(o?.model_profile_id?.trim() ? { model_profile_id: o.model_profile_id.trim() } : {}),
    ...(o?.requestId?.trim() ? { request_id: o.requestId.trim() } : {}),
    ...(o?.image ? { image: o.image } : {})
  });

  return {
    proposeAiEdit: (docId, prompt, provider = "mock", model, opts) =>
      runAi(docUrl(docId, "/ai/propose"), {
        prompt, provider, model: model?.trim() || undefined, ...optMeta(opts),
        ...(opts?.selection ? { selection: { selected_nodes: opts.selection.selected_nodes ?? [], selected_containers: opts.selection.selected_containers ?? [] } } : {})
      }, opts?.signal),

    generateAiArchitecture: (prompt, o) =>
      runAi("/api/v1/documents/generate", {
        prompt, provider: o?.provider ?? "mock", model: o?.model?.trim() || undefined,
        document_id: o?.documentId, document_title: o?.documentTitle,
        ...(o?.specMode ? { spec_mode: o.specMode } : {}),
        ...(o?.maxPages !== undefined ? { max_pages: o.maxPages } : {}),
        ...optMeta(o)
      }, o?.signal),

    askAiQuestion: (docId, question, opts) =>
      postAi<AskAiResponse>(docUrl(docId, "/ai/ask"), {
        ...(opts?.pageId !== undefined ? { page_id: opts.pageId } : {}),
        question,
        ...(opts?.selection?.selected_nodes?.length ? { selected_nodes: opts.selection.selected_nodes } : {}),
        ...(opts?.selection?.selected_containers?.length ? { selected_containers: opts.selection.selected_containers } : {}),
        ...(opts?.model_profile_id?.trim() ? { model_profile_id: opts.model_profile_id.trim() } : {}),
        ...(opts?.provider ? { provider: opts.provider } : {}),
        ...(opts?.model?.trim() ? { model: opts.model.trim() } : {}),
        ...(opts?.requestId?.trim() ? { request_id: opts.requestId.trim() } : {})
      }, opts?.signal),

    distillSpec: (req, signal) =>
      postAi<DistillSpecResponse>(
        "/api/v1/ai/distill-spec",
        {
          prompt: req.prompt,
          ...(req.provider?.trim() ? { provider: req.provider.trim() } : {}),
          ...(req.model?.trim() ? { model: req.model.trim() } : {}),
          ...(req.model_profile_id?.trim() ? { model_profile_id: req.model_profile_id.trim() } : {}),
          ...(req.request_id?.trim() ? { request_id: req.request_id.trim() } : {})
        },
        signal
      ),

    commitAiProposal: (docId, proposal) =>
      postAi<{ document: ArchitectureDocument; version: VersionSummary }>(
        docUrl(proposal.document_id ?? proposal.provenance.document_id ?? docId, "/ai/commit"),
        {
          proposal_id: proposal.proposal_id,
          expected_document_revision: proposal.provenance.base_document_revision,
          expected_topology_fingerprint: proposal.provenance.base_topology_fingerprint,
          approved: true
        }
      ),

    listSessionModels: async () => (await transport.requestJson<{ models: SessionModelProfile[] }>("/api/v1/session/models")).models ?? [],

    saveSessionModel: (input) =>
      postAi("/api/v1/session/models", {
        ...(input.id ? { id: input.id } : {}),
        provider_preset: input.provider_preset,
        protocol: input.protocol as ModelProtocol,
        model_id: input.model_id,
        ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
        ...(input.clear_api_key !== undefined ? { clear_api_key: input.clear_api_key } : {}),
        ...(input.base_url !== undefined ? { base_url: input.base_url } : {}),
        ...(input.reasoning_effort !== undefined ? { reasoning_effort: input.reasoning_effort } : {}),
        ...(input.max_output_tokens !== undefined ? { max_output_tokens: input.max_output_tokens } : {})
      }),

    deleteSessionModel: (id) => transport.requestJson(`/api/v1/session/models/${encodeURIComponent(id)}`, { method: "DELETE" }),

    testSessionModel: (input) =>
      postAi("/api/v1/session/models/test", {
        ...(input.profile_id ? { profile_id: input.profile_id } : {}),
        protocol: input.protocol,
        ...(input.model_id?.trim() ? { model_id: input.model_id.trim() } : {}),
        ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
        ...(input.base_url !== undefined ? { base_url: input.base_url } : {})
      }, undefined, SIMULATION_TIMEOUT_MS),

    getSessionByokStatus: () => transport.requestJson<SessionByokStatus>("/api/v1/session/byok"),

    setSessionByok: (provider, apiKey, baseUrl) =>
      postAi("/api/v1/session/byok", {
        provider,
        api_key: apiKey,
        ...(baseUrl !== undefined ? { base_url: baseUrl } : {})
      }),

    deleteSessionByok: (provider) =>
      transport.requestJson<SessionByokStatus>(`/api/v1/session/byok/${encodeURIComponent(provider)}`, {
        method: "DELETE"
      }),

    listChatMessages: async (docId, limit) =>
      (await transport.requestJson<{ messages?: ChatMessageDto[] }>(docUrl(docId, `/ai/messages${limit !== undefined && Number.isFinite(limit) ? `?limit=${limit}` : ""}`))).messages ?? [],

    clearChatMessages: async (docId) => {
      const body = await transport.requestJson<{ document_id?: string; cleared?: number }>(docUrl(docId, "/ai/messages"), { method: "DELETE" });
      return { document_id: body.document_id ?? docId, cleared: body.cleared ?? 0 };
    }
  };
}
