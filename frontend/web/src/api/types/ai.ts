/**
 * AI Architect proposal, SSE progress, Vision attachment, and RAM-only session model DTOs.
 */

import type { ArchitectureDocument, ValidationReport } from "./document";
import type { LayoutResult } from "./layout";

export type ModelProtocol =
  | "mock"
  | "ollama"
  | "openai"
  | "gemini"
  | "bedrock"
  | "openai_compatible"
  | "anthropic_compatible";

export type ModelStorageMode = "keyring" | "memory";

export interface SessionModelProfile {
  id: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  base_url?: string | null;
  has_api_key: boolean;
  storage_mode?: ModelStorageMode;
}

export interface SaveSessionModelInput {
  id?: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  api_key?: string | null;
  clear_api_key?: boolean;
  base_url?: string | null;
}

export interface TestSessionModelInput {
  profile_id?: string;
  protocol: ModelProtocol;
  model_id?: string;
  api_key?: string | null;
  base_url?: string | null;
}

export interface ByokTestResult {
  api_version?: string;
  provider: string;
  ok: boolean;
  status: string;
  message: string;
  latency_ms: number;
}

export interface AiImageAttachment {
  mime_type: "image/png" | "image/jpeg" | "image/webp";
  base64_data: string;
}

export type AiProgressStage =
  | "calling_provider"
  | "retrying_provider"
  | "parsing"
  | "validating"
  | "self_healing"
  | "rendering_preview"
  | "ready"
  | "failed";

export interface AiRetryProgress {
  attempt: number;
  max_attempts: number;
  status_code?: number | null;
  delay_ms: number;
  retryable: boolean;
}

export interface AiProgressEvent {
  schema_version?: number;
  request_id: string;
  provider: string;
  stage: AiProgressStage;
  round: number;
  max_rounds: number;
  message: string;
  retry?: AiRetryProgress;
}

export interface AskAiResponse {
  api_version?: string;
  request_id: string;
  provider_id: string;
  model_id: string;
  answer_markdown: string;
  prompt_redactions?: number;
}

export interface AiSelectionPayload {
  selected_nodes?: string[];
  selected_containers?: string[];
}

export interface AiHealTrace {
  round: number;
  error_count?: number;
  warning_count?: number;
  summary?: string;
  status?: string;
}

export interface AiProposalDiff {
  patch_summary?: string;
  summary?: string;
  bullet_lines?: string[];
  has_destructive_deletes?: boolean;
  affected_elements?: number;
  added_nodes?: string[];
  updated_nodes?: string[];
  deleted_nodes?: string[];
  moved_nodes?: string[];
  added_containers?: string[];
  updated_containers?: string[];
  deleted_containers?: string[];
  added_edges?: string[];
  updated_edges?: string[];
  deleted_edges?: string[];
}

export interface AiProposalDto {
  api_version?: string;
  proposal_id: string;
  document_id?: string;
  status: string;
  rounds_used: number;
  requires_approval: boolean;
  committed: boolean;
  traces?: AiHealTrace[];
  validation?: ValidationReport;
  proposed_document?: ArchitectureDocument | null;
  preview_layout?: LayoutResult | null;
  layout_preview?: LayoutResult | null;
  provenance: {
    document_id?: string;
    base_document_revision: number;
    base_topology_fingerprint: string;
    provider_id: string;
    model_id: string;
  };
  diff?: AiProposalDiff | null;
}

export interface ChatMessageDto {
  message_id: string;
  document_id: string;
  role: "user" | "assistant" | string;
  content_redacted: string;
  proposal_id?: string | null;
  model_id?: string | null;
  created_at: number;
}

export interface ChatEntry {
  id: string;
  role: "user" | "assistant";
  mode?: "ask" | "patch" | "generate";
  provider?: string;
  text: string;
  imageName?: string;
  ok?: boolean;
}
