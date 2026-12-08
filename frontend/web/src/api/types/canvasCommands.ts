/**
 * Atomic canvas mutation command DTOs (`add-element`, `auto-layout`, `move-node-parent`, `duplicate`).
 */

import type {
  ArchitectureDocument,
  DocumentSummary,
  TopologyContainer,
  TopologyEdge,
  TopologyNode,
  ValidationReport
} from "./document";
import type { VersionSummary } from "./documentHistory";
import type { LayoutResult } from "./layout";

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

export interface DuplicatePinRect {
  x: number;
  y: number;
  w?: number;
  h?: number;
}

export interface DuplicateSnapshotPayload {
  containers: TopologyContainer[];
  nodes: TopologyNode[];
  edges: TopologyEdge[];
  pin_positions?: Record<string, DuplicatePinRect>;
}

export interface DuplicateElementsRequest {
  expected_document_revision: number;
  source_page_id?: string;
  target_page_id?: string;
  selected_container_ids?: string[];
  selected_node_ids?: string[];
  snapshot?: DuplicateSnapshotPayload;
  offset_x?: number;
  offset_y?: number;
  paste_count?: number;
  request_id?: string;
}

export interface DuplicatedElementRef {
  type: "node" | "container";
  id: string;
}

export interface DuplicateElementsResponse {
  api_version?: string;
  document: ArchitectureDocument;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  topology_fingerprint: string;
  full_fingerprint: string;
  layouts: LayoutResult[];
  duplicated_ids: DuplicatedElementRef[];
  duplicated_edge_ids: string[];
  id_map: Record<string, string>;
  fidelity_warnings: string[];
}
