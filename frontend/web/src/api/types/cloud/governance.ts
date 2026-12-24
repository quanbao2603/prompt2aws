/**
 * Governance & Well-Architected Review DTOs: findings, AWS authority metadata,
 * auto-fix plans/previews, review summaries, and bundles.
 */

import type { AiProposalDto } from "../ai";
import type { BudgetEstimateEvaluation } from "../budget";
import type { ArchitectureDocument, ValidationReport } from "../document";
import type { LayoutResult } from "../layout";
import type { PricingReport } from "../workbench";

export type EvaluationScope = "topology_verifiable" | "config_metadata_required" | string;
export type FindingSource =
  | "design_time_rule"
  | "aws_security_hub"
  | "aws_config"
  | "aws_well_architected_tool"
  | string;
export type FindingSeverityValue = "critical" | "high" | "medium" | "low" | "info" | "unknown" | string;

export interface AwsAuthorityRef {
  wa_best_practice_id: string;
  security_hub_control_id?: string | null;
  aws_config_rule_id?: string | null;
  aws_doc_url: string;
  evaluation_scope: EvaluationScope;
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
  severity: FindingSeverityValue;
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
  source?: FindingSource;
  rule_default_severity?: FindingSeverityValue | null;
  authority?: AwsAuthorityRef | null;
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

export type LiveGovernanceSource = "securityhub" | "config" | "wa_tool";

export interface AwsWorkloadSummary {
  workload_id: string;
  workload_name: string;
  environment?: string | null;
  owner?: string | null;
}

export interface LiveGovernanceFinding {
  source: LiveGovernanceSource | string; finding_id: string; control_id?: string | null; config_rule_id?: string | null;
  title: string; description: string; severity: string; status: string; resource_id?: string | null; resource_type?: string | null; remediation_url?: string | null;
}
export interface LiveConfigComplianceItem {
  config_rule_id: string; resource_id?: string | null; resource_type?: string | null; compliance_type: string; region?: string | null;
}
export interface WaImprovementItem {
  question_id: string; pillar_id: string; risk: string; question_title?: string | null; improvement_plan_url?: string | null;
}
export interface WaLensReviewSummary {
  workload_id: string; lens_alias: string; high_risk_count: number; medium_risk_count: number; none_risk_count: number; unanswered_count: number; improvements: WaImprovementItem[];
}
export interface LiveGovernanceSourceReport {
  source: LiveGovernanceSource | string;
  status: string;
  findings: LiveGovernanceFinding[];
  compliance_items: LiveConfigComplianceItem[];
  wa_summary?: WaLensReviewSummary | null;
  error?: string | null;
}

export interface LiveGovernanceReport {
  region: string;
  source_reports: Record<string, LiveGovernanceSourceReport>;
  findings: LiveGovernanceFinding[];
  compliance_items: LiveConfigComplianceItem[];
  wa_summary?: WaLensReviewSummary | null;
  partial_failures: string[];
  truncated_at_limit: boolean;
}

export interface LiveGovernanceReviewBundle {
  offline: ArchitectureReviewBundle;
  live: LiveGovernanceReport;
  reconciled_review: ArchitectureReviewReport;
  node_matches: Array<{ finding_id: string; node_id: string; confidence: string }>;
  unmapped_findings: LiveGovernanceFinding[];
}
