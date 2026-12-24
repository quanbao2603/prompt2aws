import type { BudgetEstimateEvaluation } from "./budget";

export type WorkloadPreset = "dev_mvp" | "staging" | "production" | "custom";
export type PriceBasis =
  | "aws_live_api"
  | "aws_bulk_snapshot"
  | "embedded_official_snapshot"
  | "curated_fallback"
  | "free_tier_zero"
  | "unknown";

export interface NodeCostLine {
  node_id: string;
  label: string;
  service_key: string;
  sku?: string | null;
  quantity?: number | null;
  unit_monthly_usd?: number | null;
  unknown_sku?: boolean;
  price_basis?: PriceBasis;
  billing_unit?: string;
  formula_breakdown?: string;
  monthly_usd_min: number;
  monthly_usd_est: number;
  monthly_usd_max: number;
  assumption: string;
}

export interface PricingWhatIfOverride {
  sku?: string;
  quantity?: number;
  region?: string;
}

export interface PricingReport {
  engine_version: string;
  price_source: string;
  effective_date: string;
  ttl_days: number;
  confidence: string;
  currency: string;
  region: string;
  document_id: string;
  document_revision: number;
  page_id?: string;
  topology_fingerprint: string;
  line_items: NodeCostLine[];
  totals_by_container: Record<string, number>;
  total_monthly_usd_min: number;
  total_monthly_usd_est: number;
  total_monthly_usd_max: number;
  unpriced_node_ids: string[];
  unknown_sku_node_ids?: string[];
  budget_evaluation?: BudgetEstimateEvaluation;
}

export interface PricingCatalogMetadata {
  publication_date: string;
  price_table_hash: string;
  regions: string[];
  sku_hints: Record<string, string[]>;
  snapshot_source: string;
}

export interface PricingSyncResult {
  publication_date: string;
  offer_version?: string;
  regions: string[];
  service_count: number;
  sku_count: number;
  content_hash: string;
  snapshot_path_redacted: string;
  unchanged?: boolean;
  warnings?: string[];
  failed_services?: string[];
}

export interface LivePricingRequest {
  region?: string;
  profile?: string;
  page_id?: string;
  budget?: number;
  workload_preset?: WorkloadPreset;
  overrides?: Record<string, PricingWhatIfOverride>;
  force_refresh?: boolean;
}

export interface LivePricingResponse {
  pricing: PricingReport;
  live_quoted_nodes: string[];
  fallback_nodes: string[];
  budget_evaluation?: BudgetEstimateEvaluation;
}
