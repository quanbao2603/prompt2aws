import { downloadTextFile } from "../../../api/artifactDownload";
import type { PriceBasis, PricingReport, WorkloadPreset } from "../../../api/types";

export const PRICING_REGIONS =
  "us-east-1,us-east-2,us-west-1,us-west-2,eu-central-1,eu-west-1,eu-west-2,ap-south-1,ap-northeast-1,ap-southeast-1,ap-southeast-2,ca-central-1".split(",");

export const PRICING_WORKLOADS: readonly (readonly [WorkloadPreset, string])[] = [
  ["dev_mvp", "Dev / MVP"],
  ["staging", "Staging"],
  ["production", "Production"]
];

export const PRICE_BASIS_LABEL: Record<PriceBasis, string> = {
  aws_live_api: "Live API",
  aws_bulk_snapshot: "AWS Bulk",
  embedded_official_snapshot: "Baseline",
  curated_fallback: "Baseline",
  free_tier_zero: "Free $0",
  unknown: "Unknown"
};

export const CLS_SEL = "p2a-ctl";
export const ERR_PRICING_QTY = "PRICING_INVALID_QUANTITY: Must be 0..1,000,000.";
export const BUDGET_DEBOUNCE_MS = 300;

const csvCell = (v: unknown) => `"${String(v ?? "").replace(/"/g, '""')}"`;

export const parseBudgetVal = (raw: string): number | undefined => {
  const t = raw.trim();
  if (!t) return undefined;
  const n = Number(t);
  return Number.isFinite(n) && n >= 0 ? n : undefined;
};

export const parsePricingQty = (raw: string): number | undefined | null => {
  const t = raw.trim();
  if (!t) return undefined;
  const n = Number(t);
  return !Number.isFinite(n) || n < 0 || n > 1_000_000 ? null : n;
};

export const pricingCacheKey = (
  docId: string,
  rev: number,
  mode: "offline" | "live",
  profile: string,
  region: string,
  pageId: string | undefined,
  budget: number | undefined,
  workload: WorkloadPreset
) => `${docId}:${rev}:${mode}:${mode === "live" ? profile : ""}:${region}:${pageId ?? ""}:${budget ?? ""}:${workload}`;

export const exportPricingReportCsv = (docId: string, report: PricingReport) => {
  const hdr = [
    "node_id",
    "label",
    "service_key",
    "sku",
    "quantity",
    "unit_monthly_usd",
    "monthly_usd_est",
    "price_basis",
    "billing_unit",
    "formula_breakdown",
    "assumption"
  ].join(",");
  const rows = report.line_items.map((i) =>
    [
      i.node_id,
      i.label,
      i.service_key,
      i.sku ?? "",
      i.quantity ?? 1,
      i.unit_monthly_usd ?? "",
      i.monthly_usd_est.toFixed(2),
      i.price_basis ?? "",
      i.billing_unit ?? "",
      i.formula_breakdown ?? "",
      i.assumption
    ]
      .map(csvCell)
      .join(",")
  );
  downloadTextFile(`${docId}.pricing.csv`, [hdr, ...rows].join("\n"), "text/csv;charset=utf-8");
};
