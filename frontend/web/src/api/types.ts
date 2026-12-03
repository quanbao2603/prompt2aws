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

export type ThemePreset = "aws_official" | "minimal_bw" | "dark";
export type SampleId = "aws_workload_discovery" | "logical_architecture" | "shorthand_single_page";
export type ExportFormat = "svg" | "png" | "drawio" | "mermaid";
export type WorkbenchTab = "canvas" | "terraform" | "pricing" | "simulation" | "discovery";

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
}

export interface NodeGeometry {
  body_rect: IntRect;
  label_rect: IntRect;
  label_lines: string[];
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
  containers?: Record<string, { position?: { x: number; y: number }; size?: { w: number; h: number } }>;
  nodes?: Record<string, { position?: { x: number; y: number }; size?: { w: number; h: number } }>;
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
  results: CatalogIconEntry[];
}

export interface AiHealTrace {
  round: number;
  error_count?: number;
  warning_count?: number;
  summary?: string;
  status?: string;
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
  provenance: {
    document_id?: string;
    base_document_revision: number;
    base_topology_fingerprint: string;
    provider_id: string;
    model_id: string;
  };
  diff?: {
    patch_summary: string;
    bullet_lines: string[];
    has_destructive_deletes: boolean;
    affected_elements?: number;
  };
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
  ollama: boolean;
  mock: boolean;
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
      };
    }
  | {
      op: "delete_container";
      id: string;
      cascade?: boolean;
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

declare global {
  interface Window {
    __P2A_BOOTSTRAP__?: {
      apiVersion: string;
      token: string;
    };
  }
}
