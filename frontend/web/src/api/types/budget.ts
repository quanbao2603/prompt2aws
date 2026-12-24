/**
 * Shared offline monthly budget estimate evaluation DTO (`CORE-P1-5` / `W-P1-5`).
 * Advisory offline estimate comparison only — NEVER an AWS account spend limit.
 */

export interface BudgetEstimateCoverage {
  total_nodes?: number;
  priced_nodes?: number;
  unpriced_nodes?: number;
  unknown_sku_nodes?: number;
  [key: string]: unknown;
}

export interface BudgetEstimateEvaluation {
  effective_monthly_budget_usd: number | null;
  estimated_monthly_usd: number | null;
  estimate_status: "complete" | "partial" | "unavailable" | string;
  status?: "under_limit" | "exceeded" | "unavailable" | string;
  budget_evaluation?: "under_limit" | "exceeded" | "unavailable" | string;
  monthly_budget_estimate_enforced: boolean;
  monthly_budget_enforced: boolean;
  monthly_budget_advisory_mode?: string;
  coverage?: BudgetEstimateCoverage;
}
