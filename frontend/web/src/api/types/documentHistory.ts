/**
 * Version history, logical Undo/Redo cursor, and version diff DTOs.
 * Matches Rust `p2a-ports` / `p2a-application` history & `/api/v1/documents/{id}/versions` contracts.
 */

import type { ArchitectureDocument, DocumentSummary } from "./document";
import type { LayoutResult } from "./layout";

export interface VersionSummary {
  version_id: string;
  document_revision: number;
  parent_version_id?: string | null;
  actor: string;
  summary: string;
  created_at_epoch_secs: number;
}

export interface HistoryCursorDto {
  current_version_id: string | null;
  can_undo: boolean;
  can_redo: boolean;
  redo_count: number;
}

export interface VersionListResponseDto {
  api_version?: string;
  versions: VersionSummary[];
  history_cursor?: HistoryCursorDto;
}

export interface UndoRedoResponse {
  api_version?: string;
  document: ArchitectureDocument;
  summary: DocumentSummary;
  target_version_id: string;
  target_version_revision: number;
  history_cursor: HistoryCursorDto;
  layouts?: LayoutResult[];
  topology_fingerprint?: string;
  full_fingerprint?: string;
}

export interface RestoreVersionResponse {
  api_version?: string;
  document: ArchitectureDocument;
  version: VersionSummary;
  target_version_revision?: number;
  layouts?: LayoutResult[];
  topology_fingerprint?: string;
  full_fingerprint?: string;
  summary?: DocumentSummary | null;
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
