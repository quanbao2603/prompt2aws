import type { ArchitectureDocument, ValidationReport } from "../document";

export interface GeneratedArchitectureSpec {
  document_id: string;
  document_title: string;
  mode: "offline" | "ai" | string;
  markdown: string;
  page_count: number;
  node_count: number;
  edge_count: number;
  estimated_monthly_usd?: number | null;
  open_findings_count: number;
  model_used?: string | null;
}

export interface GenerateSpecResponse {
  api_version: string;
  document_id: string;
  spec: GeneratedArchitectureSpec;
}

export interface ImportMermaidResponse {
  api_version: string;
  requires_approval: boolean;
  fidelity: string;
  summary: {
    containers_mapped: number;
    nodes_mapped: number;
    edges_mapped: number;
    annotations_mapped: number;
    opaque_cells_preserved: number;
    opaque_pages_preserved: number;
    cells_skipped: number;
  };
  warnings: Array<{ code?: string; element_id?: string | null; message: string } | string>;
  validation: ValidationReport;
  document: ArchitectureDocument;
}

export type SandboxServiceKind =
  | "s3"
  | "lambda"
  | "dynamo_db"
  | "sqs"
  | "sns"
  | "event_bridge"
  | "kinesis"
  | "api_gateway"
  | "iam"
  | "kms"
  | "secrets_manager"
  | "ssm"
  | "cloud_watch_logs";

export type SandboxDeployStatus =
  | "planned"
  | "deployed"
  | "already_exists"
  | "deleted"
  | "unsupported"
  | "failed";

export interface SandboxResourceSpec {
  node_id: string;
  label: string;
  service_kind: SandboxServiceKind;
  resource_name: string;
  config?: Record<string, unknown>;
}

export interface SandboxResourceOutcome {
  node_id: string;
  label: string;
  service_kind?: SandboxServiceKind | null;
  resource_name: string;
  status: SandboxDeployStatus;
  endpoint_ref?: string | null;
  message: string;
  duration_ms: number;
}

export interface MiniStackPlanReport {
  page_id: string;
  supported: SandboxResourceSpec[];
  unsupported: SandboxResourceOutcome[];
}

export interface MiniStackDeployReport {
  page_id: string;
  endpoint: string;
  region: string;
  outcomes: SandboxResourceOutcome[];
  deployed_count: number;
  failed_count: number;
  unsupported_count: number;
}

export interface SandboxProbeOutcome {
  node_id: string;
  service_kind: SandboxServiceKind;
  resource_name: string;
  reachable: boolean;
  latency_ms: number;
  status_code?: number | null;
  error?: string | null;
}

export interface MiniStackHybridResponse {
  api_version: string;
  probes: SandboxProbeOutcome[];
  simulation: {
    run_id: string;
    document_id: string;
    document_revision: number;
    mode: string;
    status: string;
    started_at: string;
    finished_at?: string | null;
    metrics: {
      p50_latency_ms?: number;
      p95_latency_ms?: number;
      p99_latency_ms?: number;
      completed_requests?: number;
      errors?: number;
      [key: string]: unknown;
    };
    traces?: unknown[];
    errors?: string[];
  };
  provenance?: {
    source?: string;
    probed_nodes?: number;
    [key: string]: unknown;
  };
}

export interface SandboxConsoleRequest {
  endpoint?: string;
  region?: string;
  service_kind: SandboxServiceKind;
  resource_name: string;
  action: string;
  payload?: Record<string, unknown>;
}

export interface SandboxConsoleResponse {
  ok: boolean;
  status_code: number;
  latency_ms: number;
  data: unknown;
  message: string;
}
