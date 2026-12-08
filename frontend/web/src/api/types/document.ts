/**
 * Canonical architecture document, catalog, export, atomic canvas command, and SSE DTOs.
 * Matches Rust `p2a-schema`, `p2a-application`, and `/api/v1` contracts.
 */

import type {
  EdgeSemanticStylePayload,
  EdgeSimActionPayload,
  LayoutOverrides,
  LayoutResult
} from "./layout";

export type NetworkState =
  | "local-only"
  | "online-required"
  | "online-optional"
  | "pending-sync"
  | "failed-retryable"
  | "requires-approval";

export type ThemePreset = "light" | "dark" | "system";
export type ResolvedTheme = "light" | "dark";
export type ExportThemePreset = "aws_official" | "minimal_bw" | "dark";
export type SampleId =
  | "blank"
  | "aws_workload_discovery"
  | "ha_three_tier"
  | "event_driven_eda"
  | "logical_architecture"
  | "shorthand_single_page";
export type ExportFormat =
  | "svg"
  | "png"
  | "drawio"
  | "mermaid"
  | "yaml"
  | "json"
  | "drawio_multipage";
export type ExportBundleFormat = "svg_zip" | "png_zip";
export type WorkbenchTab =
  | "canvas"
  | "terraform"
  | "pricing"
  | "simulation"
  | "discovery"
  | "findings"
  | "drift";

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
  description?: string | null;
  direction?: string;
  relation?: string | null;
  style?: EdgeSemanticStylePayload | string | null;
  iac_dependency?: boolean | null;
  simulation_action?: EdgeSimActionPayload | null;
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

export interface ApprovalTokenDto {
  token_id: string;
  proposal_id: string;
  action: string;
  actor: { kind: string; client?: string; [key: string]: unknown };
  document_id: string;
  expected_revision: number;
  topology_fingerprint: string;
  expires_at_epoch_secs: number;
  nonce: string;
  signature?: string | null;
}

export interface DeleteApprovalResponseDto {
  api_version: string;
  proposal_id: string;
  approval_token: ApprovalTokenDto;
  topology_fingerprint: string;
  expires_at_epoch_secs: number;
}

export interface DeleteDocumentResponseDto {
  api_version: string;
  deleted: DocumentSummary;
}

export interface SaveCopyRequestDto {
  title?: string;
}

export interface VersionSummary {
  version_id: string;
  document_revision: number;
  actor: string;
  summary: string;
  created_at_epoch_secs: number;
}

export interface VersionDiffSummaryDto {
  added_pages: string[];
  removed_pages: string[];
  updated_pages: string[];
  added_nodes: number;
  removed_nodes: number;
  updated_nodes: number;
  added_containers: number;
  removed_containers: number;
  updated_containers: number;
  added_edges: number;
  removed_edges: number;
  updated_edges: number;
  layout_only_nodes: number;
  layout_only_containers: number;
  layout_only_edges: number;
}

export interface PageVersionDiffDto {
  page_id: string;
  page_name: string;
  status: string;
  added_node_ids: string[];
  removed_node_ids: string[];
  updated_node_ids: string[];
  added_container_ids: string[];
  removed_container_ids: string[];
  updated_container_ids: string[];
  added_edge_ids: string[];
  removed_edge_ids: string[];
  updated_edge_ids: string[];
  layout_only_node_ids: string[];
  layout_only_container_ids: string[];
  layout_only_edge_ids: string[];
}

export interface VersionDiffResponseDto {
  api_version: string;
  document_id: string;
  live_revision: number;
  version_id: string;
  version_revision: number;
  summary: VersionDiffSummaryDto;
  pages: PageVersionDiffDto[];
  snapshot_document: ArchitectureDocument;
  page_layouts: LayoutResult[];
  layout_unavailable_reason?: string | null;
}

export interface HealthCapabilities {
  edge_description?: boolean;
  max_edge_description_bytes?: number;
}

export interface HealthResponse {
  api_version: string;
  status: string;
  network_state: NetworkState;
  catalog_asset_mode: string;
  capabilities?: HealthCapabilities;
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

export interface PageMutationResponse {
  api_version?: string;
  page_id: string;
  document: ArchitectureDocument;
  document_revision: number;
  topology_fingerprint: string;
  full_fingerprint: string;
  summary: DocumentSummary;
  version: VersionSummary;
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

export interface CatalogServiceMetadata {
  entry_id: string;
  slug: string;
  name: string;
  scope: string;
  short_label?: string | null;
  description?: string | null;
  semantic_tags?: string[];
}

export interface BuiltinContainerMeta {
  id: string;
  kind: string;
  name: string;
  slug: string;
  aka?: string | null;
  asset: string;
  asset_dark?: string | null;
}

export interface CatalogMetadataResponse {
  api_version?: string;
  container_allowed_parents: Record<string, string[]>;
  services: CatalogServiceMetadata[];
  quick_connect_slugs: string[];
  builtin_containers: BuiltinContainerMeta[];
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

export type AddElementType = "node" | "container";

export interface QuickConnectFrom {
  source_node_id: string;
  edge_label?: string;
}

export interface AddElementRequest {
  expected_document_revision: number;
  page_id?: string;
  element_type: AddElementType;
  catalog_entry_id?: string;
  slug?: string;
  container_kind?: string;
  label?: string;
  subtitle?: string | null;
  preferred_parent_id?: string | null;
  quick_connect_from?: QuickConnectFrom;
  pin_position?: { x: number; y: number };
  request_id?: string;
}

export interface AddElementResponse {
  api_version?: string;
  document: ArchitectureDocument;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  topology_fingerprint: string;
  full_fingerprint: string;
  layouts: LayoutResult[];
  added_id: string;
  added_type: AddElementType;
  added_edge_id: string | null;
}

export interface AutoLayoutRequest {
  expected_document_revision: number;
  page_id?: string;
  adopt_visual_containment?: boolean;
  request_id?: string;
}

export interface AutoLayoutResponse {
  api_version?: string;
  document: ArchitectureDocument;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  topology_fingerprint: string;
  full_fingerprint: string;
  layouts: LayoutResult[];
  adopted_count: number;
}

export interface MoveNodeParentRequest {
  expected_document_revision: number;
  page_id?: string;
  node_id: string;
  new_parent_id: string | null;
  pin_position?: { x: number; y: number };
  request_id?: string;
}

export interface MoveNodeParentResponse {
  document: ArchitectureDocument;
  topology_fingerprint: string;
  full_fingerprint: string;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  layouts: LayoutResult[];
}

export interface ExportArtifactResponse {
  api_version: string;
  format: string;
  mime_type: string;
  fidelity: string;
  provenance?: Record<string, unknown>;
  warnings: Array<{ code?: string; message: string } | string>;
  validation?: ValidationReport;
  validation_gate?: "warn" | "block" | string;
  content: {
    encoding: "utf-8" | "base64" | string;
    data: string;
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
