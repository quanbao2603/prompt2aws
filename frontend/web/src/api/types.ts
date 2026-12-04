/**
 * Versioned `/api/v1` DTO types matching Rust `p2a-schema`, `p2a-layout`, `p2a-iac`,
 * `p2a-simulation`, and `p2a-application` JSON contracts.
 *
 * Security invariant (`AGENTS.md` §7.3 & §15):
 * - Session tokens and BYOK keys exist strictly in volatile memory; never persisted in browser storage.
 */

export type NetworkState =
  | "local-only"
  | "online-required"
  | "online-optional"
  | "pending-sync"
  | "failed-retryable"
  | "requires-approval";

export type ThemePreset = "light" | "dark" | "system";
export type ExportThemePreset = "aws_official" | "minimal_bw" | "dark";
export type SampleId =
  | "blank"
  | "aws_workload_discovery"
  | "ha_three_tier"
  | "event_driven_eda"
  | "logical_architecture"
  | "shorthand_single_page";
export type ExportFormat = "svg" | "png" | "drawio" | "mermaid";
export type WorkbenchTab =
  | "canvas"
  | "terraform"
  | "pricing"
  | "simulation"
  | "discovery"
  | "findings"
  | "drift";

export interface IntRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface IntPoint {
  x: number;
  y: number;
}

export interface ContainerGeometry {
  outer_rect: IntRect;
  header_rect: IntRect;
  content_rect: IntRect;
  pinned?: boolean;
}

export interface NodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
  pinned?: boolean;
}

export interface EdgeRoute {
  points: IntPoint[];
  label_rect?: IntRect | null;
}

export interface LayoutResult {
  page_id: string;
  bounds: IntRect;
  topology_fingerprint: string;
  full_fingerprint: string;
  containers: Record<string, ContainerGeometry>;
  nodes: Record<string, NodeGeometry>;
  edges: Record<string, EdgeRoute>;
}

export interface CatalogRef {
  slug: string;
  entry_id?: string | null;
  asset?: string | null;
  kind?: string | null;
  category?: string | null;
}

export interface IconRef {
  asset?: string | null;
  slug?: string | null;
}

export interface TopologyContainer {
  id: string;
  kind: string;
  label: string;
  subtitle?: string | null;
  parent?: string | null;
  icon_ref?: IconRef | null;
  border_style?: string | null;
  metadata?: Record<string, unknown>;
}

export interface TopologyNode {
  id: string;
  kind: string;
  label: string;
  subtitle?: string | null;
  parent?: string | null;
  catalog_ref?: CatalogRef | null;
  icon_ref?: IconRef | null;
  metadata?: Record<string, unknown>;
}

export interface TopologyEdge {
  id: string;
  from: string;
  to: string;
  label?: string | null;
  direction?: string;
  relation?: string | null;
  style?: string | null;
}

export interface LayoutOverrides {
  containers?: Record<
    string,
    {
      x?: number;
      y?: number;
      w?: number;
      h?: number;
      pinned?: boolean;
      locked?: boolean;
      collapsed?: boolean;
      position?: { x: number; y: number };
      size?: { w: number; h: number };
    }
  >;
  nodes?: Record<
    string,
    {
      x?: number;
      y?: number;
      w?: number;
      h?: number;
      pinned?: boolean;
      position?: { x: number; y: number };
      size?: { w: number; h: number };
    }
  >;
  edges?: Record<string, unknown>;
}

export interface ArchitecturePage {
  id: string;
  name: string;
  direction?: string;
  profiles?: string[];
  topology: {
    containers: TopologyContainer[];
    nodes: TopologyNode[];
    edges: TopologyEdge[];
    annotations?: Array<{ id: string; text: string }>;
  };
  layout_overrides?: LayoutOverrides;
}

export interface ArchitectureDocument {
  schema_version: number;
  document_revision: number;
  meta: {
    id: string;
    title: string;
    description?: string | null;
    tags?: string[];
    default_region?: string | null;
  };
  pages: ArchitecturePage[];
}

export interface ValidationIssue {
  code: string;
  severity: "error" | "warning" | "info";
  element_id?: string | null;
  message: string;
  suggestion?: string | null;
}

export interface ValidationReport {
  issues: ValidationIssue[];
}

export interface DocumentSummary {
  id: string;
  title: string;
  document_revision: number;
  topology_fingerprint: string;
  full_fingerprint: string;
}

export interface VersionSummary {
  version_id: string;
  document_revision: number;
  actor: string;
  summary: string;
  created_at_epoch_secs: number;
}

export interface HealthResponse {
  api_version: string;
  status: string;
  network_state: NetworkState;
  catalog_asset_mode: string;
}

export interface DocumentLayoutResponse {
  api_version: string;
  document_revision: number;
  topology_fingerprint: string;
  full_fingerprint: string;
  document: ArchitectureDocument;
  validation: ValidationReport;
  layouts: LayoutResult[];
}

export interface CatalogIconEntry {
  id: string;
  kind: string;
  name: string;
  full_name?: string | null;
  slug: string;
  category?: string | null;
  aka?: string | null;
  asset: string;
  asset_dark?: string | null;
}

export interface CatalogSearchResponse {
  api_version: string;
  asset_mode: string;
  total_icons?: number;
  release_date?: string | null;
  content_hash?: string;
  results: CatalogIconEntry[];
}

export interface CatalogSyncResponse {
  api_version: string;
  sync: {
    cache_dir: string;
    asset_mode: string;
    release_date?: string | null;
    content_hash: string;
    archive_sha256: string;
    total_icons: number;
    svg_assets_written: number;
    unchanged: boolean;
  };
}

export type ByokProvider = "openai" | "gemini" | "bedrock" | "openai_compatible";

export type ModelProtocol =
  | "mock"
  | "ollama"
  | "openai"
  | "gemini"
  | "bedrock"
  | "openai_compatible"
  | "anthropic_compatible";

export interface SessionModelProfile {
  id: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  base_url?: string | null;
  has_api_key: boolean;
}

export interface SaveSessionModelInput {
  id?: string;
  provider_preset: string;
  protocol: ModelProtocol;
  model_id: string;
  api_key?: string | null;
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
  | "parsing"
  | "validating"
  | "self_healing"
  | "rendering_preview"
  | "ready"
  | "failed";

export interface AiProgressEvent {
  request_id: string;
  provider: string;
  stage: AiProgressStage;
  round: number;
  max_rounds: number;
  message: string;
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

export interface ExportArtifactResponse {
  api_version: string;
  format: string;
  mime_type: string;
  fidelity: string;
  provenance?: Record<string, unknown>;
  warnings: Array<{ code?: string; message: string } | string>;
  content: {
    encoding: "utf-8" | "base64" | string;
    data: string;
  };
}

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
  monthly_usd_min: number;
  monthly_usd_est: number;
  monthly_usd_max: number;
  assumption: string;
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
  topology_fingerprint: string;
  line_items: NodeCostLine[];
  totals_by_container: Record<string, number>;
  total_monthly_usd_min: number;
  total_monthly_usd_est: number;
  total_monthly_usd_max: number;
  unpriced_node_ids: string[];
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

export interface DiscoveryPreviewResponse {
  api_version: string;
  provenance: Record<string, unknown>;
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

export interface ByokStatusMap {
  openai: boolean;
  gemini: boolean;
  bedrock?: boolean;
  openai_compatible?: boolean;
  ollama: boolean;
  mock: boolean;
  openai_compatible_base_url?: string | null;
}

export interface LayoutOperationPayload {
  op: "pin_node" | "unpin_node" | "pin_container" | "unpin_container";
  id: string;
  position?: { x: number; y: number };
  size?: { w: number; h: number };
}

export interface LayoutPatchRequestPayload {
  expected_document_revision: number;
  patch: {
    patch_kind: "layout";
    patch_version: 1;
    target_page_id: string;
    base_full_fingerprint: string;
    source: { actor: "canvas"; request_id: string };
    operations: LayoutOperationPayload[];
  };
}

export type PinNodePatchPayload = LayoutPatchRequestPayload;

export type TopologyOperationPayload =
  | {
      op: "add_container";
      container: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string;
        parent?: string;
      };
    }
  | {
      op: "add_node";
      node: {
        id: string;
        kind: string;
        label: string;
        subtitle?: string;
        parent?: string;
        catalog_ref?: {
          catalog_id: string;
          entry_id: string;
          kind: string;
          slug: string;
          asset?: string;
        };
        icon_ref?: { asset?: string; slug?: string };
      };
    }
  | {
      op: "update_node";
      id: string;
      changes: {
        label?: string;
        subtitle?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "move_node_parent";
      id: string;
      parent: string | null;
    }
  | {
      op: "delete_node";
      id: string;
      cascade?: boolean;
    }
  | {
      op: "update_container";
      id: string;
      changes: {
        label?: string;
        subtitle?: string | null;
        parent?: string | null;
      };
    }
  | {
      op: "delete_container";
      id: string;
      cascade?: boolean;
    }
  | {
      op: "add_edge";
      edge: {
        id: string;
        from: string;
        to: string;
        label?: string;
        direction?: "one_way" | "bidirectional" | "none";
      };
    }
  | {
      op: "delete_edge";
      id: string;
    };

export interface TopologyPatchRequestPayload {
  expected_document_revision: number;
  patch: {
    patch_kind: "topology";
    patch_version: 1;
    target_page_id: string;
    base_topology_fingerprint: string;
    summary: string;
    source: { actor: "canvas"; request_id: string };
    operations: TopologyOperationPayload[];
  };
}

export interface SseEnvelope {
  schema_version: number;
  event: string;
  data: Record<string, unknown>;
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

declare global {
  interface Window {
    __P2A_BOOTSTRAP__?: {
      apiVersion: string;
      token: string;
    };
  }
}
