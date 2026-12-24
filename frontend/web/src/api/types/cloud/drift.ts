import type { ArchitectureDocument, ValidationReport } from "../document";
import type { DiscoveryProvenance } from "./discovery";
import type { LayoutResult } from "../layout";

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

export interface DriftMatchSuggestion {
  source_identity_key: string;
  source_element_id: string;
  source_resource_type: string;
  source_label: string;
  diagram_element_id: string;
  diagram_identity_key: string;
  diagram_resource_type: string;
  diagram_label: string;
  is_container: boolean;
  suggested_terraform_address?: string | null;
  suggested_arn?: string | null;
  suggested_cfn_logical_id?: string | null;
  confidence: string;
  reason: string;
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
  suggested_matches?: DriftMatchSuggestion[];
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
  source_rel_path?: string;
  source_kind?: string;
  source_id?: string;
  source_content?: string;
  diagram_to_iac_target_files?: string[];
  discovery_provenance?: DiscoveryProvenance;
  partial_failures?: Array<{ service?: string; message?: string } | string>;
  comparison: SourceComparisonBundle;
}

export interface DriftCompareCloudRequest {
  target: "mock" | "ministack" | "ministack-live" | "aws-live";
  region?: string;
  profile?: string;
  ministack_endpoint?: string;
  aws_session_id?: string;
  access_key_id?: string;
  secret_access_key?: string;
  session_token?: string;
  requested_services?: string[];
  policy?: string;
  page_id?: string;
}

export interface WorkspaceIacFileContentResponse {
  api_version?: string;
  rel_path: string;
  source_kind: string;
  content: string;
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
