/**
 * MCP Proposal Approval Inbox & Cross-Process Sync DTOs (`WLP-3`, `ADR-013`).
 */

import type {
  ApprovalTokenDto,
  ArchitectureDocument,
  DocumentSummary,
  ValidationReport,
  VersionSummary
} from "./document";
import type { LayoutResult } from "./layout";

export type McpProposalActor =
  | string
  | { mcp_agent?: { client: string }; kind?: string; client?: string }
  | null;

export interface McpProposalDiffDto {
  patch_summary?: string;
  summary?: string;
  added?: number;
  updated?: number;
  deleted?: number;
  added_ids?: string[];
  updated_ids?: string[];
  deleted_ids?: string[];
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
  has_destructive_deletes?: boolean;
  affected_elements?: number;
}

export interface McpProposalSummaryDto {
  schema_version?: number;
  proposal_id: string;
  document_id: string;
  base_revision: number;
  fingerprint: string;
  status: "pending_approval" | "approved_by_human" | "expired" | string;
  created_at_epoch_secs: number;
  expires_at_epoch_secs?: number | null;
  actor?: McpProposalActor;
  diff?: McpProposalDiffDto | null;
  kind?: string;
  proposal_subtype?: string | null;
  state_revision?: number;
  is_pre_document_draft?: boolean;
  preview_kind?: string;
  summary_redacted?: string | null;
}

export interface McpProposalListResponseDto {
  api_version: string;
  schema_version?: number;
  proposals: McpProposalSummaryDto[];
  next_cursor?: string | null;
}

export interface RestoreSnapshotPreviewInfoDto {
  version_id: string;
  target_version_revision: number;
  live_revision: number;
  snapshot_summary?: Record<string, unknown> | null;
}

export interface DeleteImpactPreviewInfoDto {
  document_id: string;
  document_title: string;
  expected_revision: number;
  page_count: number;
  node_count: number;
  container_count: number;
  edge_count: number;
}

export interface DriftSyncPreviewInfoDto {
  direction: string;
  source_rel_path: string;
  source_kind: string;
  source_fingerprint: string;
  target_rel_path: string;
  hcl_preview?: string | null;
  topology_patch_summary?: string | null;
}

export interface McpProposalPreviewDto {
  api_version: string;
  schema_version: number;
  proposal_id: string;
  document_id: string;
  base_revision: number;
  fingerprint: string;
  status: string;
  actor?: McpProposalActor;
  created_at_epoch_secs: number;
  expires_at_epoch_secs?: number | null;
  diff?: McpProposalDiffDto | null;
  proposed_document?: ArchitectureDocument | null;
  page_layouts: LayoutResult[];
  validation: ValidationReport;
  preview_kind?: "topology_candidate" | "restore_snapshot" | "delete_impact" | "drift_sync" | string;
  kind?: string;
  proposal_subtype?: string | null;
  state_revision?: number;
  is_pre_document_draft?: boolean;
  restore_info?: RestoreSnapshotPreviewInfoDto | null;
  delete_impact?: DeleteImpactPreviewInfoDto | null;
  drift_info?: DriftSyncPreviewInfoDto | null;
}

export type McpDecisionKind = "mark_approved" | "approve" | "reject";

export interface McpDecideRequestDto {
  decision: McpDecisionKind;
  expected_document_revision?: number;
  expected_state_revision?: number;
  approval_token?: ApprovalTokenDto | null;
}

export interface McpDecideResponseDto {
  api_version: string;
  proposal_id: string;
  kind?: string;
  status: "approved_by_human" | "committed" | "applied" | "deleted" | "rejected" | string;
  committed: boolean;
  deleted?: boolean;
  document_id?: string;
  document_revision?: number;
  written_rel_paths?: string[];
  summary_redacted?: string;
  approval_token_id?: string;
  document?: ArchitectureDocument;
  summary?: DocumentSummary;
  version?: VersionSummary;
}
