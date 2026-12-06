/**
 * AI Architect proposal/generate/commit and RAM-only session model profile API port.
 */

import { AI_REQUEST_TIMEOUT_MS, SIMULATION_TIMEOUT_MS, type TransportPort } from "./transport";
import type {
  AiImageAttachment,
  AiProposalDto,
  AiSelectionPayload,
  ArchitectureDocument,
  ByokTestResult,
  ChatMessageDto,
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
  requestId?: string;
  image?: AiImageAttachment | null;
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
  return {
    async proposeAiEdit(docId, prompt, provider = "mock", model, opts) {
      const raw = await transport.requestJson<AiProposalDto>(
        `/api/v1/documents/${encodeURIComponent(docId)}/ai/propose`,
        {
          method: "POST",
          timeoutMs: AI_REQUEST_TIMEOUT_MS,
          ...(opts?.signal ? { signal: opts.signal } : {}),
          body: JSON.stringify({
            prompt,
            provider,
            model: model && model.trim() ? model.trim() : undefined,
            ...(opts?.model_profile_id && opts.model_profile_id.trim()
              ? { model_profile_id: opts.model_profile_id.trim() }
              : {}),
            ...(opts?.requestId && opts.requestId.trim()
              ? { request_id: opts.requestId.trim() }
              : {}),
            ...(opts?.selection
              ? {
                  selection: {
                    selected_nodes: opts.selection.selected_nodes ?? [],
                    selected_containers: opts.selection.selected_containers ?? []
                  }
                }
              : {}),
            ...(opts?.image ? { image: opts.image } : {})
          })
        }
      );
      return normalizeProposal(raw);
    },

    async generateAiArchitecture(prompt, options) {
      const raw = await transport.requestJson<AiProposalDto>("/api/v1/documents/generate", {
        method: "POST",
        timeoutMs: AI_REQUEST_TIMEOUT_MS,
        ...(options?.signal ? { signal: options.signal } : {}),
        body: JSON.stringify({
          prompt,
          provider: options?.provider ?? "mock",
          model: options?.model && options.model.trim() ? options.model.trim() : undefined,
          ...(options?.model_profile_id && options.model_profile_id.trim()
            ? { model_profile_id: options.model_profile_id.trim() }
            : {}),
          document_id: options?.documentId,
          document_title: options?.documentTitle,
          ...(options?.requestId && options.requestId.trim()
            ? { request_id: options.requestId.trim() }
            : {}),
          ...(options?.image ? { image: options.image } : {})
        })
      });
      return normalizeProposal(raw);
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
