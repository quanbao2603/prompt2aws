/**
 * AI Architect proposal/generate/commit and RAM-only session model profile API port.
 */

import { AI_REQUEST_TIMEOUT_MS, SIMULATION_TIMEOUT_MS, type TransportPort } from "./transport";
import type {
  AiImageAttachment,
  AiProposalDto,
  AiSelectionPayload,
  ArchitectureDocument,
  AskAiResponse,
  ByokTestResult,
  ChatMessageDto,
  LongSpecMode,
  ModelProtocol,
  SaveSessionModelInput,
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
  const postAiJson = <T>(
    path: string,
    payload: Record<string, unknown>,
    signal?: AbortSignal
  ): Promise<T> =>
    transport.requestJson<T>(path, {
      method: "POST",
      timeoutMs: AI_REQUEST_TIMEOUT_MS,
      ...(signal ? { signal } : {}),
      body: JSON.stringify(payload)
    });

  const runAiRequest = async (
    path: string,
    payload: Record<string, unknown>,
    signal?: AbortSignal
  ): Promise<AiProposalDto> => normalizeProposal(await postAiJson<AiProposalDto>(path, payload, signal));

  const optMeta = (o?: { model_profile_id?: string; requestId?: string; image?: AiImageAttachment | null }) => ({
    ...(o?.model_profile_id?.trim() ? { model_profile_id: o.model_profile_id.trim() } : {}),
    ...(o?.requestId?.trim() ? { request_id: o.requestId.trim() } : {}),
    ...(o?.image ? { image: o.image } : {})
  });

  return {
    proposeAiEdit(docId, prompt, provider = "mock", model, opts) {
      return runAiRequest(
        `/api/v1/documents/${encodeURIComponent(docId)}/ai/propose`,
        {
          prompt,
          provider,
          model: model?.trim() || undefined,
          ...optMeta(opts),
          ...(opts?.selection
            ? {
                selection: {
                  selected_nodes: opts.selection.selected_nodes ?? [],
                  selected_containers: opts.selection.selected_containers ?? []
                }
              }
            : {})
        },
        opts?.signal
      );
    },

    generateAiArchitecture(prompt, options) {
      return runAiRequest(
        "/api/v1/documents/generate",
        {
          prompt,
          provider: options?.provider ?? "mock",
          model: options?.model?.trim() || undefined,
          document_id: options?.documentId,
          document_title: options?.documentTitle,
          ...(options?.specMode ? { spec_mode: options.specMode } : {}),
          ...(options?.maxPages !== undefined ? { max_pages: options.maxPages } : {}),
          ...optMeta(options)
        },
        options?.signal
      );
    },

    askAiQuestion(docId, question, opts) {
      return postAiJson<AskAiResponse>(
        `/api/v1/documents/${encodeURIComponent(docId)}/ai/ask`,
        {
          ...(opts?.pageId !== undefined ? { page_id: opts.pageId } : {}),
          question,
          ...(opts?.selection?.selected_nodes?.length
            ? { selected_nodes: opts.selection.selected_nodes }
            : {}),
          ...(opts?.selection?.selected_containers?.length
            ? { selected_containers: opts.selection.selected_containers }
            : {}),
          ...(opts?.model_profile_id?.trim() ? { model_profile_id: opts.model_profile_id.trim() } : {}),
          ...(opts?.provider ? { provider: opts.provider } : {}),
          ...(opts?.model?.trim() ? { model: opts.model.trim() } : {}),
          ...(opts?.requestId?.trim() ? { request_id: opts.requestId.trim() } : {})
        },
        opts?.signal
      );
    },

    commitAiProposal(docId, proposal) {
      const targetDocId = proposal.document_id ?? proposal.provenance.document_id ?? docId;
      return transport.requestJson<{ document: ArchitectureDocument; version: VersionSummary }>(
        `/api/v1/documents/${encodeURIComponent(targetDocId)}/ai/commit`,
        {
          method: "POST",
          body: JSON.stringify({
            proposal_id: proposal.proposal_id,
            expected_document_revision: proposal.provenance.base_document_revision,
            expected_topology_fingerprint: proposal.provenance.base_topology_fingerprint,
            approved: true
          })
        }
      );
    },

    async listSessionModels() {
      const body = await transport.requestJson<{ models: SessionModelProfile[] }>(
        "/api/v1/session/models"
      );
      return body.models ?? [];
    },

    saveSessionModel(input) {
      return transport.requestJson<{ model: SessionModelProfile; models: SessionModelProfile[] }>(
        "/api/v1/session/models",
        {
          method: "POST",
          body: JSON.stringify({
            ...(input.id ? { id: input.id } : {}),
            provider_preset: input.provider_preset,
            protocol: input.protocol as ModelProtocol,
            model_id: input.model_id,
            ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
            ...(input.clear_api_key !== undefined ? { clear_api_key: input.clear_api_key } : {}),
            ...(input.base_url !== undefined ? { base_url: input.base_url } : {})
          })
        }
      );
    },

    deleteSessionModel(id) {
      return transport.requestJson<{ deleted_id: string; models: SessionModelProfile[] }>(
        `/api/v1/session/models/${encodeURIComponent(id)}`,
        { method: "DELETE" }
      );
    },

    testSessionModel(input) {
      return transport.requestJson<ByokTestResult>("/api/v1/session/models/test", {
        method: "POST",
        timeoutMs: SIMULATION_TIMEOUT_MS,
        body: JSON.stringify({
          ...(input.profile_id ? { profile_id: input.profile_id } : {}),
          protocol: input.protocol,
          ...(input.model_id && input.model_id.trim() ? { model_id: input.model_id.trim() } : {}),
          ...(input.api_key !== undefined ? { api_key: input.api_key } : {}),
          ...(input.base_url !== undefined ? { base_url: input.base_url } : {})
        })
      });
    },

    async listChatMessages(docId, limit) {
      const qs = limit !== undefined && Number.isFinite(limit) ? `?limit=${limit}` : "";
      const body = await transport.requestJson<{ messages?: ChatMessageDto[] }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/ai/messages${qs}`
      );
      return body.messages ?? [];
    },

    async clearChatMessages(docId) {
      const body = await transport.requestJson<{ document_id?: string; cleared?: number }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/ai/messages`,
        { method: "DELETE" }
      );
      return {
        document_id: body.document_id ?? docId,
        cleared: body.cleared ?? 0
      };
    }
  };
}
