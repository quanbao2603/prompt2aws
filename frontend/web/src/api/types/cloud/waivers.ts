import type { AiProposalDto } from "../ai";
import type { ArchitectureDocument, ValidationReport } from "../document";
import type { LayoutResult } from "../layout";

export interface PolicyWaiver {
  waiver_id: string;
  finding_id: string;
  reason: string;
  owner: string;
  created_at_epoch_secs: number;
  expires_at_epoch_secs: number;
  approved_by: string;
  source_revision: number;
}

export interface WorkspaceWaiversResponse {
  api_version?: string;
  configured: boolean;
  default_waivers_file?: string | null;
  file_exists?: boolean;
  waiver?: PolicyWaiver;
  waivers: PolicyWaiver[];
}

export interface UpsertWaiverInput {
  waiver_id?: string;
  finding_id: string;
  reason: string;
  owner: string;
  expires_at_epoch_secs: number;
  approved_by?: string;
  source_revision?: number;
  document_id?: string;
  confirmed: boolean;
}

export interface DriftPreviewDiagramResponse {
  api_version?: string;
  document_id: string;
  proposed_document: ArchitectureDocument;
  page_layouts: LayoutResult[];
  validation?: ValidationReport;
  diff?: AiProposalDto["diff"] | null;
}
