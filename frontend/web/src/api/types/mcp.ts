/**
 * MCP Proposal Approval Inbox & Cross-Process Sync DTOs (`WLP-3`).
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
}

export interface McpProposalListResponseDto {
  api_version: string;
  schema_version?: number;
  proposals: McpProposalSummaryDto[];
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
  proposed_document: ArchitectureDocument;
  page_layouts: LayoutResult[];
  validation: ValidationReport;
}

export type McpDecisionKind = "mark_approved" | "approve" | "reject";

export interface McpDecideRequestDto {
  decision: McpDecisionKind;
  expected_document_revision?: number;
  approval_token?: ApprovalTokenDto | null;
}

export interface McpDecideResponseDto {
  api_version: string;
  proposal_id: string;
  status: "approved_by_human" | "committed" | "rejected" | string;
  committed: boolean;
  approval_token_id?: string;
  document?: ArchitectureDocument;
  summary?: DocumentSummary;
  version?: VersionSummary;
}
