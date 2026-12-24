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

export type ReasoningEffort = "auto" | "none" | "low" | "medium" | "high";

export interface SessionModelProfile {
  id: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  base_url?: string | null;
  has_api_key: boolean;
  storage_mode?: ModelStorageMode;
  reasoning_effort?: ReasoningEffort | null;
  max_output_tokens?: number | null;
}

export interface SaveSessionModelInput {
  id?: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  api_key?: string | null;
  clear_api_key?: boolean;
  base_url?: string | null;
  reasoning_effort?: ReasoningEffort | null;
  max_output_tokens?: number | null;
}

export interface TestSessionModelInput {
  profile_id?: string;
  protocol: ModelProtocol;
  model_id?: string;
  api_key?: string | null;
  base_url?: string | null;
  reasoning_effort?: ReasoningEffort | null;
}

export interface ByokTestResult {
  api_version?: string;
  provider: string;
  ok: boolean;
  status: string;
  message: string;
  latency_ms: number;
}

export interface ByokProviderReadiness {
  openai: boolean;
  gemini: boolean;
  bedrock: boolean;
  openai_compatible: boolean;
  anthropic_compatible: boolean;
  ollama: boolean;
  mock: boolean;
}

export interface SessionByokStatus {
  api_version?: string;
  providers: ByokProviderReadiness;
  openai_compatible_base_url?: string | null;
  storage_mode: "memory" | "keyring" | "env" | "mixed" | string;
  session_storage_mode?: "memory" | string;
  sources?: Record<string, string>;
  deleted_provider?: string;
}

export interface AiImageAttachment {
  mime_type: "image/png" | "image/jpeg" | "image/webp";
  base64_data: string;
}

export type LongSpecMode = "auto" | "standard" | "single_page" | "multi_page";

export type AiProgressStage =
  | "calling_provider"
  | "retrying_provider"
  | "analyzing_spec"
  | "decomposing_blueprint"
  | "synthesizing_page"
  | "auditing_coverage"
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

export interface AiDeltaEvent {
  request_id: string;
  document_id?: string;
  delta: string;
  seq?: number;
  done?: boolean;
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

export interface SpecRequirementDto {
  id: string;
  title: string;
  priority: "hard" | "soft" | string;
  section_hint?: number | null;
  expected_services: string[];
  target_page_id: string;
}

export interface PlannedPageDto {
  page_id: string;
  page_name: string;
  tier_focus?: string;
  section_indices?: number[];
  estimated_services?: string[];
  shared_boundary_refs?: string[];
}

export interface ArchitectureBlueprintDto {
  project_summary: string;
  requirements: SpecRequirementDto[];
  pages: PlannedPageDto[];
  cross_page_links?: unknown[];
  source_sections?: unknown[];
  assumptions?: string[];
  ambiguities?: string[];
  unknown_services?: string[];
  blueprint_hash?: string;
}

export type CoverageItemStatus = "exact" | "partial" | "missing" | "ambiguous" | "unsupported" | string;

export interface SpecCoverageItemDto {
  requirement_id: string;
  title: string;
  priority: string;
  status: CoverageItemStatus;
  covered_by_node_ids: string[];
  covered_by_edge_ids: string[];
  missing_services: string[];
  source_section_indices: number[];
  confidence: number;
  evidence_summary: string;
  requires_human_review: boolean;
}

export interface SpecCoverageReportDto {
  policy_version: string;
  total_requirements: number;
  exact_count: number;
  partial_count: number;
  missing_count: number;
  ambiguous_count: number;
  unsupported_count: number;
  coverage_pct: number;
  threshold_pct: number;
  passes_threshold: boolean;
  hard_requirements_satisfied: boolean;
  items: SpecCoverageItemDto[];
  source_digest: string;
  catalog_content_hash: string;
  ruleset_hash: string;
}

export interface LongSpecProvenanceDto {
  source_digest: string;
  section_manifest_digest: string;
  prompt_contract_version: string;
  budget?: unknown;
  catalog_content_hash: string;
  ruleset_hash: string;
  used_fallback_single_page: boolean;
  cumulative_tokens: number;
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
  page_layouts?: LayoutResult[];
  blueprint?: ArchitectureBlueprintDto | null;
  coverage_report?: SpecCoverageReportDto | null;
  long_spec_provenance?: LongSpecProvenanceDto | null;
  resolved_intent?: "generate" | "patch";
  intent_reason?: string;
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
  streaming?: boolean;
}

export interface DistillSpecRequest {
  prompt: string;
  provider?: string;
  model?: string;
  model_profile_id?: string;
  request_id?: string;
}

export type DistillMode = "ai" | "deterministic";

export interface DistillSpecResponse {
  api_version?: string;
  request_id: string;
  provider_id: string;
  model_id: string;
  brief_markdown: string;
  input_chars: number;
  output_chars: number;
  detected_services: string[];
  prompt_redactions: number;
  mode: DistillMode;
}
