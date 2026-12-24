import React from "react";

import type { PricingReport, WorkloadPreset } from "../../../api/types";
import { IcoCheck, IcoDownload } from "../../SvgIcon";
import { PositiveNumericTextInput } from "../NumericInput";
import { CLS_SEL, PRICING_REGIONS, PRICING_WORKLOADS } from "./pricingHelpers";
import { JsonDownloadBtn, OptSel } from "../WorkbenchShared";

export interface PricingToolbarProps {
  docId: string;
  report: PricingReport;
  document: { pages: Array<{ id: string; name: string }> } | null | undefined;
  effectivePageId: string | undefined;
  mode: "offline" | "live";
  region: string;
  workload: WorkloadPreset;
  profile: string;
  profiles: string[];
  budget: string;
  autoSyncState: "idle" | "syncing" | "offline";
  whatIfActive: boolean;
  hasDraftEdits: boolean;
  liveMeta: { quoted: number; fallback: number } | null;
  busy: boolean;
  canSync: boolean;
  canLive: boolean;
  canApplyPatch: boolean;
  onModeChange: (m: "offline" | "live") => void;
  onRegionChange: (r: string) => void;
  onWorkloadChange: (w: WorkloadPreset) => void;
  onProfileChange: (p: string) => void;
  onBudgetChange: (b: string) => void;
  onPageChange: (id: string) => void;
  onSyncPrices: () => void;
  onForceRefresh: () => void;
  onExportCsv: () => void;
  onRecalculateWhatIf: () => void;
  onSaveAll: () => void;
  onReset: () => void;
}

export const PricingToolbar: React.FC<PricingToolbarProps> = ({
  docId,
  report,
  document,
  effectivePageId,
  mode,
  region,
  workload,
  profile,
  profiles,
  budget,
  autoSyncState,
  whatIfActive,
  hasDraftEdits,
  liveMeta,
  busy,
  canSync,
  canLive,
  canApplyPatch,
  onModeChange,
  onRegionChange,
  onWorkloadChange,
  onProfileChange,
  onBudgetChange,
  onPageChange,
  onSyncPrices,
  onForceRefresh,
  onExportCsv,
  onRecalculateWhatIf,
  onSaveAll,
  onReset
}) => (
  <>
    <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="flex items-center gap-2 text-sm font-bold">
            <span className="font-bold p2a-aws">$</span>
            {mode === "live" ? "Live AWS Price List Estimate" : "Offline Monthly AWS Cost Estimate"}
          </h2>
          {autoSyncState !== "idle" ? (
            <span data-testid="pricing-autosync-status" className="rounded-full border px-2 py-0.5 p2a-xs p2a-muted">
              {autoSyncState === "syncing" ? "Syncing AWS prices..." : "Offline baseline"}
            </span>
          ) : null}
          {whatIfActive || hasDraftEdits ? (
            <span data-testid="pricing-whatif-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 p2a-xs font-semibold">
              What-if (unsaved)
            </span>
          ) : null}
          {liveMeta ? (
            <span data-testid="pricing-live-meta" className="p2a-badge-success rounded-full border px-2 py-0.5 p2a-xs font-semibold">
              Live {liveMeta.quoted} · Fallback {liveMeta.fallback}
            </span>
          ) : null}
        </div>
        <p className="text-xs p2a-muted">
          {report.region} · {report.effective_date} · {report.price_source} · {report.confidence}
          {effectivePageId ? ` · ${effectivePageId}` : ""}
        </p>
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        {canSync ? (
          <button
            type="button"
            data-testid="pricing-sync-btn"
            disabled={busy}
            onClick={onSyncPrices}
            title="Refresh official AWS bulk prices for services in this diagram"
            className="p2a-btn-card"
          >
            Sync Prices
          </button>
        ) : null}
        {mode === "live" ? (
          <button
            type="button"
            data-testid="pricing-force-refresh-btn"
            disabled={busy || !canLive}
            onClick={onForceRefresh}
            className="p2a-btn-card"
          >
            Refresh
          </button>
        ) : null}
        <button type="button" data-testid="pricing-export-csv-btn" onClick={onExportCsv} className="p2a-btn-card">
          <IcoDownload className="h-3.5 w-3.5" /> CSV
        </button>
        <JsonDownloadBtn filename={`${docId}.pricing.json`} data={report} ariaLabel="Download Report JSON" />
      </div>
    </div>

    <div className="p2a-card mb-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border px-2.5 py-2">
      <div className="flex flex-wrap items-center gap-1.5">
        <OptSel
          ariaLabel="Pricing Mode"
          testId="pricing-mode-toggle"
          value={mode}
          disabled={busy}
          className={CLS_SEL}
          onChange={(m) => onModeChange(m === "live" ? "live" : "offline")}
          options={[["offline", "Offline"], ["live", "Live AWS"]] as const}
        />
        <OptSel
          ariaLabel="Pricing Region"
          testId="pricing-region-select"
          value={region}
          disabled={busy}
          onChange={onRegionChange}
          className={CLS_SEL}
          options={PRICING_REGIONS}
        />
        <OptSel
          ariaLabel="Workload Preset"
          testId="pricing-workload-select"
          value={workload}
          disabled={busy}
          onChange={(w) => onWorkloadChange(w as WorkloadPreset)}
          className={CLS_SEL}
          options={PRICING_WORKLOADS}
        />
        {mode === "live" ? (
          <OptSel
            ariaLabel="AWS Profile"
            testId="pricing-profile-select"
            value={profile}
            disabled={busy}
            className={CLS_SEL}
            onChange={onProfileChange}
            options={[["", "Default chain"], ...profiles.map((p) => [p, p] as const)]}
          />
        ) : null}
        <PositiveNumericTextInput
          ariaLabel="Budget ($/mo)"
          testId="pricing-budget-input"
          allowDecimal
          placeholder="Budget $/mo"
          value={budget}
          onChange={onBudgetChange}
          className="p2a-ctl w-32"
        />
        {document && document.pages.length > 0 ? (
          <OptSel
            ariaLabel="Pricing Page"
            testId="pricing-page-select"
            value={effectivePageId ?? ""}
            disabled={busy}
            onChange={onPageChange}
            className={CLS_SEL}
            options={document.pages.map((p) => [p.id, p.name] as const)}
          />
        ) : null}
      </div>
      <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          data-testid="pricing-recalc-btn"
          disabled={busy || !hasDraftEdits}
          onClick={onRecalculateWhatIf}
          className="p2a-btn-amber"
        >
          Run What-If
        </button>
        {canApplyPatch && hasDraftEdits ? (
          <button type="button" data-testid="pricing-save-all-btn" disabled={busy} onClick={onSaveAll} className="p2a-btn-navy">
            <IcoCheck className="h-3.5 w-3.5" /> Save All Pricing Edits
          </button>
        ) : null}
        {whatIfActive || hasDraftEdits ? (
          <button type="button" disabled={busy} onClick={onReset} className={CLS_SEL}>
            Reset
          </button>
        ) : null}
      </div>
    </div>
  </>
);
