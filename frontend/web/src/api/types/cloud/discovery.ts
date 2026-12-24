import type { ArchitectureDocument, ValidationReport } from "../document";
import type { LayoutResult } from "../layout";

export type DiscoveryTargetName = "mock" | "ministack" | "ministack-live" | "aws-live";

export interface DiscoveryCapabilityEntry {
  can_discover?: boolean;
  can_render?: boolean;
  can_deploy?: boolean;
  can_destroy?: boolean;
  can_read_logs?: boolean;
  can_price?: boolean;
  supports_local?: boolean;
  requires_approval?: boolean;
  [key: string]: unknown;
}

export interface DiscoveryTargetInfo {
  target: string;
  kind: "aws_live" | "ministack" | "mock" | string;
  available: boolean;
  supports_local: boolean;
  capabilities: Record<string, DiscoveryCapabilityEntry>;
  unavailable_reason?: string | null;
}

export interface DiscoveryTargetsResponse {
  api_version: string;
  targets: DiscoveryTargetInfo[];
  aws_profiles: string[];
  credential_source: string;
  redacted_status: string;
  aws_sso_available?: boolean;
}

export interface AwsSsoDeviceAuthDto {
  device_session_id: string;
  user_code: string;
  verification_uri: string;
  verification_uri_complete: string;
  expires_in_secs: number;
  interval_secs: number;
}

export interface AwsSsoAccountDto {
  account_id: string;
  account_name: string;
  email_address?: string | null;
}

export interface AwsSsoRoleDto {
  account_id: string;
  role_name: string;
}

export type AwsSsoPollResponseDto =
  | { api_version: string; outcome: { status: "pending"; interval_secs: number } }
  | { api_version: string; outcome: { status: "authorized"; accounts: AwsSsoAccountDto[] } }
  | { api_version: string; outcome: { status: "expired" } };

export interface AwsSsoCredentialsGrantDto {
  aws_session_id: string;
  account_id: string;
  role_name: string;
  access_key_id_masked: string;
  expires_at_epoch_secs: number;
}

export interface DiscoveryProvenance {
  scan_id?: string;
  target_kind?: string;
  region?: string;
  account_alias?: string | null;
  catalog_content_hash?: string;
  scanned_at_epoch_secs?: number;
  truncated_at_limit?: boolean;
  capabilities_snapshot?: Record<string, DiscoveryCapabilityEntry>;
  [key: string]: unknown;
}

export interface DiscoveryMergeSummary {
  matched_existing_nodes?: string[];
  added_nodes?: string[] | number;
  stale_candidates?: string[];
  preserved_pinned_overrides?: number;
  updated_nodes?: number;
  preserved_pins?: number;
  added_containers?: number;
  [key: string]: unknown;
}

export interface MinistackHealthResult {
  api_version: string;
  reachable: boolean;
  endpoint: string;
  status_code?: number | null;
  latency_ms: number;
  message: string;
}

export interface DiscoveryPreviewResponse {
  api_version: string;
  scan_id?: string;
  truncated_at_limit?: boolean;
  capabilities_snapshot?: Record<string, DiscoveryCapabilityEntry>;
  provenance: DiscoveryProvenance;
  merge_summary: DiscoveryMergeSummary;
  unknown_resource_ids: string[];
  partial_failures: Array<{ service?: string; message?: string } | string>;
  validation: ValidationReport;
  proposed_document: ArchitectureDocument;
  layout_preview?: LayoutResult | null;
  requires_approval: boolean;
}
