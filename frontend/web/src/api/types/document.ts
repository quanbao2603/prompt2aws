/**
 * Canonical architecture document, catalog, export, atomic canvas command, and SSE DTOs.
 * Matches Rust `p2a-schema`, `p2a-application`, and `/api/v1` contracts.
 */

import type { WorkbenchTab } from "../../components/workbench/tabRegistry";
import type { CopyableExportFormat, ExportBundleFormat, ExportFormat } from "../exportFormatRegistry";
import type {
  EdgeSemanticStylePayload,
  EdgeSimActionPayload,
  LayoutOverrides,
  LayoutResult
} from "./layout";

export type {
  HistoryCursorDto,
  PageVersionDiffDto,
  RestoreVersionResponse,
  UndoRedoResponse,
  VersionDiffResponseDto,
  VersionDiffSummaryDto,
  VersionListResponseDto
} from "./documentHistory";

export interface VersionSummary {
  version_id: string;
  document_revision: number;
  parent_version_id?: string | null;
  actor: string;
  summary: string;
  created_at_epoch_secs: number;
}

export interface DocumentMutationResult {
  document: ArchitectureDocument;
  topology_fingerprint: string;
  full_fingerprint: string;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  layouts: LayoutResult[];
}
export type {
  AddElementRequest,
  AddElementResponse,
  AddElementType,
  AutoLayoutRequest,
  AutoLayoutResponse,
  DuplicateElementsRequest,
  DuplicateElementsResponse,
  DuplicatePinRect,
  DuplicateSnapshotPayload,
  DuplicatedElementRef,
  MoveNodeParentRequest,
  MoveNodeParentResponse,
  QuickConnectFrom
} from "./canvasCommands";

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
  | "shorthand_single_page"
  | "serverless_incident_remediation"
  | "aws_static_website"
  | "aws_serverless_api"
  | "aws_ec2_web_rds"
  | "aws_ecs_fargate_app"
  | "aws_cicd_container_pipeline"
  | "aws_data_lake"
  | "aws_realtime_streaming"
  | "aws_iot_telemetry"
  | "aws_eks_microservices"
  | "aws_step_functions_saga"
  | "aws_bedrock_rag_genai"
  | "aws_ml_training_pipeline"
  | "aws_multi_region_dr"
  | "aws_security_landing_zone"
  | "aws_amplify_fullstack"
  | "aws_app_runner_web"
  | "aws_appsync_graphql_api"
  | "aws_ec2_efs_cms"
  | "aws_documentdb_web_app"
  | "aws_global_accelerator_app"
  | "aws_gamelift_multiplayer"
  | "aws_s3_thumbnail_pipeline"
  | "aws_ses_email_notifications"
  | "aws_webhook_ingestion"
  | "aws_scheduled_cron_jobs"
  | "aws_serverless_cqrs"
  | "aws_ecs_scheduled_worker"
  | "aws_fargate_queue_worker"
  | "aws_ecs_blue_green_deploy"
  | "aws_ecs_efs_shared_storage"
  | "aws_batch_hpc_containers"
  | "aws_eks_observability_mesh"
  | "aws_eks_gitops_security"
  | "aws_redshift_bi_warehouse"
  | "aws_msk_kafka_analytics"
  | "aws_emr_spark_lakehouse"
  | "aws_digital_twin_iot"
  | "aws_sftp_file_transfer"
  | "aws_centralized_backup"
  | "aws_database_migration_dms"
  | "aws_hybrid_transit_network"
  | "aws_privatelink_saas_provider"
  | "aws_saas_appflow_integration"
  | "aws_secops_hub_compliance";

export interface SampleIconSummary {
  slug: string;
  label: string;
  asset: string;
}

export interface SampleTemplateCatalogEntry {
  id: Exclude<SampleId, "blank">;
  title: string;
  subtitle: string;
  category: string;
  level: 1 | 2 | 3;
  node_count: number;
  edge_count: number;
  primary_icons: SampleIconSummary[];
}
export type { CopyableExportFormat, ExportBundleFormat, ExportFormat, WorkbenchTab };

export interface CatalogRef {
  catalog_id?: string;
  entry_id?: string | null;
  kind?: string | null;
  category?: string | null;
  slug: string;
  asset?: string | null;
  service_entry_id?: string | null;
  aliases?: string[];
  catalog_content_hash?: string | null;
}

export interface IconRef {
  namespace?: string;
  icon_id?: string;
  asset?: string | null;
  slug?: string | null;
}

export interface AwsResourceRef {
  arn?: string | null;
  resource_id?: string | null;
  region?: string | null;
  source: "manual" | "aws_discovery" | "ministack" | string;
}

export interface ContainerIacSlot {
  resource_type?: string | null;
  resource_name?: string | null;
  custom_args?: Record<string, unknown>;
}

export type NodeIacSlot = ContainerIacSlot;

export interface NodePricingSlot {
  region?: string | null;
  sku?: string | null;
  unit?: string | null;
  quantity?: number | null;
  usage_profile?: Record<string, unknown>;
}

export interface SimEndpoint {
  id: string;
  method: string;
  path: string;
  status: number;
  target_node_id?: string | null;
}

export interface NodeSimProfile {
  enabled?: boolean | null;
  latency_ms?: number | null;
  failure_rate_pct?: number | null;
  concurrency_limit?: number | null;
  cache_hit_rate_pct?: number | null;
  queue_max_depth?: number | null;
  cold_start_enabled?: boolean | null;
  requests_per_second?: number | null;
  endpoints?: SimEndpoint[];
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
  iac?: ContainerIacSlot | null;
  aws_ref?: AwsResourceRef | null;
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
  iac?: NodeIacSlot | null;
  pricing?: NodePricingSlot | null;
  simulation?: NodeSimProfile | null;
  aws_ref?: AwsResourceRef | null;
  custom_data?: Record<string, unknown>;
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

export type AnnotationKind = "note" | "callout" | "legend";

export interface TopologyAnnotation {
  id: string;
  kind: AnnotationKind;
  text: string;
  attach_to?: string | null;
  parent?: string | null;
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
    annotations?: TopologyAnnotation[];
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

export interface HealthCapabilities {
  edge_description?: boolean;
  max_edge_description_bytes?: number;
  max_import_bytes?: number;
  max_iac_file_bytes?: number;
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
