/**
 * Workbench & Governance DTOs: Terraform, Pricing, Simulation, Discovery, Well-Architected, Drift.
 */

import type { AiProposalDto } from "./ai";
import type { BudgetEstimateEvaluation } from "./budget";
import type { ArchitectureDocument, ValidationReport } from "./document";
import type { LayoutResult } from "./layout";

export type IacTargetFormat = "terraform" | "cloudformation" | "cdk";

export interface TerraformBundle {
  provenance: {
    generator_version: string;
    document_id: string;
    document_revision: number;
    page_id: string;
    topology_fingerprint: string;
    catalog_content_hash: string;
  };
  files: Record<string, string>;
  mapped_resources: string[];
  unmapped_ids: string[];
  warnings: Array<{ code: string; element_id: string; message: string }>;
  requires_approval: boolean;
}

export interface NodeCostLine {
  node_id: string;
  label: string;
  service_key: string;
  sku?: string | null;
  quantity?: number | null;
  unit_monthly_usd?: number | null;
  unknown_sku?: boolean;
  monthly_usd_min: number;
  monthly_usd_est: number;
  monthly_usd_max: number;
  assumption: string;
}

export interface PricingWhatIfOverride {
  sku?: string;
  quantity?: number;
  region?: string;
}

export interface PricingReport {
  engine_version: string;
  price_source: string;
  effective_date: string;
  ttl_days: number;
  confidence: string;
  currency: string;
  region: string;
  document_id: string;
  document_revision: number;
  page_id?: string;
  topology_fingerprint: string;
  line_items: NodeCostLine[];
  totals_by_container: Record<string, number>;
  total_monthly_usd_min: number;
  total_monthly_usd_est: number;
  total_monthly_usd_max: number;
  unpriced_node_ids: string[];
  unknown_sku_node_ids?: string[];
  budget_evaluation?: BudgetEstimateEvaluation;
}

export interface SimulationRun {
  run_id: string;
  document_id: string;
  document_revision: number;
  mode: string;
  status: string;
  started_at: string;
  finished_at?: string | null;
  metrics: {
    engine_version?: string;
    seed?: number;
    events_processed?: number;
    completed_requests?: number;
    errors?: number;
    throttles?: number;
    cache_hits?: number;
    cycle_drops?: number;
    limit_hit?: boolean;
    p50_latency_ms?: number;
    p95_latency_ms?: number;
    p99_latency_ms?: number;
    bottleneck_node_ids?: string[];
    [key: string]: unknown;
  };
  traces: Array<{
    request_id?: number;
    node_id?: string;
    hop?: number;
    outcome?: string;
    latency_ms?: number;
  }>;
  errors: string[];
}

export type DiscoveryTargetName = "mock" | "ministack" | "ministack-live" | "aws-live";

export interface DiscoveryCapabilityEntry {
  can_discover?: boolean;
  can_render?: boolean;
  can_deploy?: boolean;
  can_destroy?: boolean;
  can_read_logs?: boolean;
  can_price?: boolean;
  supports_local?: boolean;
  requires_approval?: boolean;
  [key: string]: unknown;
}

export interface DiscoveryTargetInfo {
  target: string;
  kind: "aws_live" | "ministack" | "mock" | string;
  available: boolean;
  supports_local: boolean;
  capabilities: Record<string, DiscoveryCapabilityEntry>;
  unavailable_reason?: string | null;
}

export interface DiscoveryTargetsResponse {
  api_version: string;
  targets: DiscoveryTargetInfo[];
  aws_profiles: string[];
  credential_source: string;
  redacted_status: string;
}

export interface DiscoveryProvenance {
  scan_id?: string;
  target_kind?: string;
  region?: string;
  account_alias?: string | null;
  catalog_content_hash?: string;
  scanned_at_epoch_secs?: number;
  truncated_at_limit?: boolean;
  capabilities_snapshot?: Record<string, DiscoveryCapabilityEntry>;
  [key: string]: unknown;
}

export interface DiscoveryPreviewResponse {
  api_version: string;
  scan_id?: string;
  truncated_at_limit?: boolean;
  capabilities_snapshot?: Record<string, DiscoveryCapabilityEntry>;
  provenance: DiscoveryProvenance;
  merge_summary: {
    added_nodes?: number;
    updated_nodes?: number;
    preserved_pins?: number;
    added_containers?: number;
    [key: string]: unknown;
  };
  unknown_resource_ids: string[];
  partial_failures: Array<{ service?: string; message?: string } | string>;
  validation: ValidationReport;
  proposed_document: ArchitectureDocument;
  layout_preview?: LayoutResult | null;
  requires_approval: boolean;
}

export interface FindingEvidence {
  element_id: string;
  field: string;
  observed: string;
  expected: string;
}

export interface RemediationStep {
  step: string;
  target_id?: string | null;
  iac_hint?: string | null;
}

export interface ArchitectureFinding {
  finding_id: string;
  rule_id: string;
  pillar: string;
  severity: "critical" | "high" | "medium" | "low" | "info" | "unknown" | string;
  status: "open" | "acknowledged" | "waived" | "resolved" | "not_applicable" | "unknown" | string;
  affected_ids: string[];
  title: string;
  rationale: string;
  evidence: FindingEvidence[];
  remediation: RemediationStep[];
  confidence: string;
  source_fingerprint: string;
  rule_version: string;
  active_waiver_id?: string | null;
  waiver_note?: string | null;
  autofix_available?: boolean;
}

export interface AutoFixPlan {
  finding_id: string;
  rule_id: string;
  patch: {
    patch_kind?: string;
    patch_version?: number;
    document_revision?: number | null;
    target_page_id: string;
    base_topology_fingerprint: string;
    base_full_fingerprint?: string | null;
    summary: string;
    source?: unknown;
    operations: Array<Record<string, unknown>>;
  };
  summary: string;
  rationale: string;
  requires_approval: boolean;
}

export interface CostDeltaReport {
  before_estimate: PricingReport;
  proposed_estimate: PricingReport;
  delta_monthly_usd: number;
  percentage_delta: number;
  assumptions_changed: string[];
}

export interface PatchGuardrailPreview {
  committed: boolean;
  proposed_review: ArchitectureReviewReport;
  cost_delta: CostDeltaReport;
  iac_proposal: unknown;
}

export interface FindingAutoFixPreview {
  api_version?: string;
  document_id?: string;
  document_revision?: number;
  proposal_id?: string;
  proposal?: AiProposalDto;
  auto_fix: AutoFixPlan;
  proposed_document: ArchitectureDocument;
  guardrail_preview: PatchGuardrailPreview;
  after_layout: {
    validation: ValidationReport;
    layouts: LayoutResult[];
  };
  edit_gate_fingerprint: string;
  committed: boolean;
}

export interface ReviewSummary {
  total_findings: number;
  open_count: number;
  unknown_count: number;
  waived_count: number;
  expired_waivers_count: number;
  not_applicable_count: number;
  blocking_guardrails: number;
  by_severity: Record<string, number>;
  by_pillar: Record<string, number>;
}

export interface ArchitectureReviewReport {
  engine_version: string;
  ruleset_version: string;
  ruleset_hash: string;
  document_id: string;
  document_revision: number;
  topology_fingerprint: string;
  strict_guardrails: boolean;
  guardrail_passed: boolean;
  summary: ReviewSummary;
  findings: ArchitectureFinding[];
}

export interface ArchitectureReviewBundle {
  review: ArchitectureReviewReport;
  pricing: PricingReport;
  budget_evaluation?: BudgetEstimateEvaluation;
  markdown_report: string;
}

export interface HclDiagnostic {
  code: string;
  severity: "error" | "warning" | string;
  file: string;
  line: number;
  message: string;
}

export interface HclValidationReport {
  valid: boolean;
  mode: string;
  files_hashes: Record<string, string>;
  block_count: number;
  resource_addresses: string[];
  diagnostics: HclDiagnostic[];
}

export interface DriftFieldDiff {
  field: string;
  diagram_value?: string | null;
  source_value?: string | null;
}

export interface DriftItem {
  identity_key: string;
  element_id: string;
  resource_type: string;
  kind: string;
  severity: string;
  stale_candidate: boolean;
  field_diffs: DriftFieldDiff[];
  recommended_action: string;
  requires_approval: boolean;
}

export interface DriftReport {
  report_id: string;
  policy: string;
  diagram_id: string;
  diagram_revision: number;
  diagram_topology_fingerprint: string;
  source_kind: string;
  source_id: string;
  source_fingerprint: string;
  items: DriftItem[];
  stale_candidates: string[];
  in_sync_count: number;
  requires_approval: boolean;
}

export interface SourceComparisonBundle {
  import_preview: {
    source_kind: string;
    source_id: string;
    mapped_count: number;
    unknown_resources: Array<{ address: string; resource_type: string; raw_summary: string }>;
    requires_approval: boolean;
    warnings: Array<{ code: string; element_id: string; message: string }>;
  };
  drift: DriftReport;
  source_to_diagram_proposal: {
    proposal_id: string;
    document_id: string;
    document_revision: number;
    requires_approval: boolean;
    layout_pins_preserved: boolean;
    stale_candidates_preserved: string[];
    topology_patch: {
      summary: string;
      operations: unknown[];
    };
  };
  diagram_to_iac_proposal: {
    proposal_id: string;
    document_id: string;
    document_revision: number;
    requires_approval: boolean;
    presentation_only_skipped: boolean;
    operations: unknown[];
    proposed_hcl_preview: string;
    validation?: HclValidationReport | null;
  };
}

export interface WorkspaceIacFileEntry {
  rel_path?: string;
  relative_path?: string;
  size_bytes: number;
  extension?: string;
  source_kind?: string;
}

export interface DriftCompareResponse {
  proposal_id?: string;
  document_id: string;
  document_revision: number;
  requires_approval: boolean;
  approval_token?: unknown;
  base_topology_fingerprint?: string;
  comparison: SourceComparisonBundle;
}

export interface DriftSyncApplyRequest {
  direction: "iac_to_diagram" | "diagram_to_iac";
  proposal_id: string;
  expected_document_revision: number;
  base_topology_fingerprint: string;
  approval_token: unknown;
  request_id?: string;
  target_rel_path?: string;
}

export interface DriftSyncApplyResponse {
  api_version?: string;
  direction?: string;
  applied?: boolean;
  document?: ArchitectureDocument;
  written_path?: string;
  outcome?: {
    direction: string;
    written_files?: string[];
    committed_document?: ArchitectureDocument;
  };
}

export interface OpaqueIacResourceDto {
  address?: string;
  resource_type?: string;
  raw_summary?: string;
  [key: string]: unknown;
}

export interface IacImportWarningDto {
  code?: string;
  element_id?: string;
  message?: string;
}

export interface IacImportPreviewPayload {
  source_kind: string;
  source_id?: string;
  document: ArchitectureDocument;
  mapped_count?: number;
  unknown_resources?: OpaqueIacResourceDto[];
  unmapped_resources?: OpaqueIacResourceDto[];
  warnings?: Array<IacImportWarningDto | string>;
  validation?: ValidationReport | HclValidationReport | null;
  requires_approval?: boolean;
}

export interface IacImportPreviewResponse {
  api_version: string;
  requires_approval: boolean;
  preview: IacImportPreviewPayload;
  page_layouts?: LayoutResult[];
  layout_unavailable_reason?: string | null;
}
