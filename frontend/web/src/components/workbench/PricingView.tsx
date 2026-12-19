import React, { useEffect, useMemo, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { DocumentApiPort, WorkbenchApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  PriceBasis,
  PricingReport,
  PricingWhatIfOverride,
  TopologyOperationPayload,
  WorkloadPreset
} from "../../api/types";
import { makeTopologyPatch } from "../../canvas/topologyPatchBuilder";
import { IcoCheck, IcoDownload } from "../SvgIcon";
import {
  BudgetEstimateBanner,
  EmptyWorkbenchNotice,
  errMsg,
  JsonDownloadBtn,
  MetricCard,
  OptSel,
  useWorkbenchTask,
  WorkbenchError
} from "./WorkbenchShared";

const REGIONS =
  "us-east-1,us-east-2,us-west-1,us-west-2,eu-central-1,eu-west-1,eu-west-2,ap-south-1,ap-northeast-1,ap-southeast-1,ap-southeast-2,ca-central-1".split(",");
const WORKLOADS: readonly (readonly [WorkloadPreset, string])[] = [
  ["dev_mvp", "Dev / MVP"],
  ["staging", "Staging"],
  ["production", "Production"]
];
const BASIS_LABEL: Record<PriceBasis, string> = {
  aws_live_api: "Live API",
  aws_bulk_snapshot: "Bulk",
  embedded_official_snapshot: "Official",
  curated_fallback: "Curated",
  free_tier_zero: "Free $0",
  unknown: "Unknown"
};
const csvCell = (v: unknown) => `"${String(v ?? "").replace(/"/g, '""')}"`;
const CLS_SEL = "p2a-ctl";
const CLS_TD = "px-3 py-2";
const ERR_QTY = "PRICING_INVALID_QUANTITY: Must be 0..1,000,000.";

export interface PricingViewProps {
  api: WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;
  docId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  cachedPricing?: { key: string; report: PricingReport } | null;
  onCachePricing?: (entry: { key: string; report: PricingReport }) => void;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
}

export const PricingWorkbenchView: React.FC<PricingViewProps> = ({
  api,
  docId,
  activePageId,
  document,
  cachedPricing,
  onCachePricing,
  onSelectPage,
  onDocMutated
}) => {
  const [region, setRegion] = useState("us-east-1");
  const [mode, setMode] = useState<"offline" | "live">("offline");
  const [workload, setWorkload] = useState<WorkloadPreset>("production");
  const [profile, setProfile] = useState("");
  const [profiles, setProfiles] = useState<string[]>([]);
  const [skuHints, setSkuHints] = useState<Record<string, string[]>>({});
  const [liveMeta, setLiveMeta] = useState<{ quoted: number; fallback: number } | null>(null);
  const [budget, setBudget] = useState("");
  const [localPageId, setLocalPageId] = useState(activePageId ?? "");
  const [report, setReport] = useState<PricingReport | null>(cachedPricing?.report ?? null);
  const [drafts, setDrafts] = useState<Record<string, { sku: string; quantity: string }>>({});
  const [whatIfActive, setWhatIfActive] = useState(false);
  const { busy, error, setError, notice, setNotice, run: runBusy } = useWorkbenchTask();

  useEffect(() => {
    setLocalPageId(activePageId ?? document?.pages[0]?.id ?? "");
  }, [activePageId, document?.pages]);

  useEffect(() => {
    const loader = api.getPricingCatalog;
    if (!loader) return;
    let alive = true;
    void loader()
      .then((c) => {
        if (alive && c?.sku_hints) setSkuHints(c.sku_hints);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [api]);

  useEffect(() => {
    if (mode !== "live") return;
    const loader = api.getDiscoveryTargets;
    if (!loader) return;
    let alive = true;
    void loader()
      .then((res) => {
        if (alive && Array.isArray(res?.aws_profiles)) setProfiles(res.aws_profiles);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [api, mode]);

  const effectivePageId = localPageId || activePageId || document?.pages[0]?.id || undefined;
  const parsedBudget = budget.trim() ? Number(budget) : undefined;
  const validBudget = parsedBudget !== undefined && Number.isFinite(parsedBudget) && parsedBudget >= 0 ? parsedBudget : undefined;
  const docRev = document?.document_revision ?? 0;

  const loadPricing = async (
    targetMode: "offline" | "live",
    targetRegion: string,
    targetPageId: string | undefined,
    targetWorkload: WorkloadPreset,
    targetProfile: string,
    b: number | undefined,
    overrides: Record<string, PricingWhatIfOverride> = {},
    forceRefresh = false
  ) => {
    if (targetMode === "live" && api.estimatePricingLive) {
      const res = await api.estimatePricingLive(docId, {
        region: targetRegion,
        page_id: targetPageId,
        budget: b,
        workload_preset: targetWorkload,
        ...(targetProfile ? { profile: targetProfile } : {}),
        ...(Object.keys(overrides).length > 0 ? { overrides } : {}),
        force_refresh: forceRefresh
      });
      setLiveMeta({ quoted: res.live_quoted_nodes.length, fallback: res.fallback_nodes.length });
      return res.pricing;
    }
    setLiveMeta(null);
    return api.getPricingReport(docId, { region: targetRegion, pageId: targetPageId, budget: b, workloadPreset: targetWorkload });
  };

  const fetchPricing = (
    targetMode: "offline" | "live",
    targetRegion: string,
    targetPageId: string | undefined,
    targetWorkload: WorkloadPreset,
    targetProfile: string,
    b: number | undefined,
    keepNotice = false,
    forceRefresh = false
  ) => {
    setError(null);
    if (!keepNotice && !forceRefresh) setNotice(null);
    return loadPricing(targetMode, targetRegion, targetPageId, targetWorkload, targetProfile, b, {}, forceRefresh).then((r) => {
      setReport(r);
      onCachePricing?.({ key: `${docId}:${docRev}:${targetRegion}:${targetPageId ?? ""}:${b ?? ""}:${targetWorkload}`, report: r });
      setDrafts({});
      setWhatIfActive(false);
      return r;
    });
  };

  useEffect(() => {
    if (!docId) return undefined;
    const key = `${docId}:${docRev}:${region}:${effectivePageId ?? ""}:${validBudget ?? ""}:${workload}`;
    if (cachedPricing && cachedPricing.key === key) {
      setReport(cachedPricing.report);
      return undefined;
    }
    let active = true;
    void fetchPricing(mode, region, effectivePageId, workload, profile, validBudget, true).then(
      (r) => {
        if (active && r.region) setRegion(r.region);
      },
      (err: unknown) => active && setError(errMsg(err))
    );
    return () => {
      active = false;
    };
  }, [api, docId, docRev, effectivePageId, region, validBudget, workload, mode, profile, cachedPricing, onCachePricing]);

  const hasDraftEdits = useMemo(() => Object.keys(drafts).length > 0, [drafts]);
  const unknownSet = useMemo(() => new Set(report?.unknown_sku_node_ids ?? []), [report?.unknown_sku_node_ids]);

  const parseQty = (raw: string): number | undefined | null => {
    const t = raw.trim();
    if (!t) return undefined;
    const n = Number(t);
    return !Number.isFinite(n) || n < 0 || n > 1_000_000 ? null : n;
  };

  const buildOverrides = (): Record<string, PricingWhatIfOverride> | null => {
    const overrides: Record<string, PricingWhatIfOverride> = {};
    for (const [nodeId, cell] of Object.entries(drafts)) {
      const qty = parseQty(cell.quantity);
      if (qty === null) {
        setError(ERR_QTY);
        return null;
      }
      overrides[nodeId] = {
        ...(cell.sku.trim() ? { sku: cell.sku.trim() } : {}),
        ...(qty !== undefined ? { quantity: qty } : {})
      };
    }
    return overrides;
  };

  const handleRecalculateWhatIf = () => {
    const overrides = buildOverrides();
    if (!overrides) return;
    void runBusy(async () => {
      if (mode === "live" && api.estimatePricingLive) {
        const res = await api.estimatePricingLive(docId, {
          region,
          page_id: effectivePageId,
          budget: validBudget,
          workload_preset: workload,
          ...(profile ? { profile } : {}),
          overrides
        });
        setLiveMeta({ quoted: res.live_quoted_nodes.length, fallback: res.fallback_nodes.length });
        setReport(res.pricing);
      } else {
        setReport(await api.estimatePricingWhatIf(docId, { region, page_id: effectivePageId, budget: validBudget, workload_preset: workload, overrides }));
      }
      setWhatIfActive(true);
    });
  };

  const handleSyncPrices = (all = false) => {
    const syncFn = api.syncOfficialPricing;
    if (!syncFn) return;
    void runBusy(async () => {
      const res = await syncFn({ regions: [region], ...(all ? {} : { document_id: docId }) });
      const warns = [...(res.warnings ?? []), ...(res.failed_services ?? []).map((s) => `failed: ${s}`)];
      setNotice(`Synced ${res.sku_count} SKUs (${res.service_count} services, ${res.publication_date}).${warns.length ? ` ${warns.join("; ")}` : ""}`);
      await fetchPricing(mode, region, effectivePageId, workload, profile, validBudget, true, true).then(() => undefined);
    });
  };

  const handleSavePricingIds = (targetIds: string[]) => {
    if (!api.applyTopologyPatch || !document || targetIds.length === 0) return;
    const ops: TopologyOperationPayload[] = [];
    for (const nodeId of targetIds) {
      const cell = drafts[nodeId];
      const line = report?.line_items.find((l) => l.node_id === nodeId);
      const sku = (cell?.sku ?? line?.sku ?? "").trim();
      const qty = parseQty(cell?.quantity ?? (line?.quantity != null ? String(line.quantity) : ""));
      if (qty === null) return setError(ERR_QTY);
      ops.push({
        op: "update_node" as const,
        id: nodeId,
        changes: { pricing: { region, ...(sku ? { sku } : {}), ...(qty !== undefined ? { quantity: qty } : {}) } }
      });
    }
    const targetPage = effectivePageId ?? document.pages[0]?.id ?? "page_1";
    const singleId = targetIds.length === 1 ? targetIds[0] : null;
    void runBusy(async () => {
      await api.applyTopologyPatch!(
        docId,
        makeTopologyPatch(
          targetPage,
          document.document_revision,
          report?.topology_fingerprint ?? "",
          singleId ? `Update pricing for ${singleId}` : `Update pricing for ${targetIds.length} nodes`,
          `web-price-${Date.now()}`,
          ops
        )
      );
      setDrafts((prev) => {
        const n = { ...prev };
        for (const id of targetIds) delete n[id];
        return n;
      });
      setNotice(singleId ? `Saved pricing for "${singleId}" to diagram.` : `Saved pricing for ${targetIds.length} nodes in 1 batch.`);
      await onDocMutated?.();
    });
  };

  const handleExportCsv = () => {
    if (!report) return;
    const hdr = ["node_id", "label", "service_key", "sku", "quantity", "unit_monthly_usd", "monthly_usd_est", "price_basis", "billing_unit", "formula_breakdown", "assumption"].join(",");
    const rows = report.line_items.map((i) =>
      [i.node_id, i.label, i.service_key, i.sku ?? "", i.quantity ?? 1, i.unit_monthly_usd ?? "", i.monthly_usd_est.toFixed(2), i.price_basis ?? "", i.billing_unit ?? "", i.formula_breakdown ?? "", i.assumption].map(csvCell).join(",")
    );
    downloadTextFile(`${docId}.pricing.csv`, [hdr, ...rows].join("\n"), "text/csv;charset=utf-8");
  };

  if (!docId) return <EmptyWorkbenchNotice title="Offline AWS Cost Estimator" />;
  if (!report && error) return <WorkbenchError message={error} />;
  if (!report) return <div className="p-6 text-sm p2a-muted">Calculating AWS pricing...</div>;

  return (
    <div className="p2a-view">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="flex items-center gap-2 text-sm font-bold">
              <span className="font-bold p2a-aws">$</span>
              {mode === "live" ? "Live AWS Price List Estimate" : "Offline Monthly AWS Cost Estimate"}
            </h2>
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
        <div className="flex flex-wrap items-center gap-1.5">
          <OptSel ariaLabel="Pricing Mode" testId="pricing-mode-toggle" value={mode} disabled={busy} className={CLS_SEL} onChange={(m) => setMode(m === "live" ? "live" : "offline")} options={[["offline", "Offline"], ["live", "Live AWS"]] as const} />
          <OptSel ariaLabel="Pricing Region" testId="pricing-region-select" value={region} disabled={busy} onChange={(r) => setRegion(r)} className={CLS_SEL} options={REGIONS} />
          <OptSel ariaLabel="Workload Preset" testId="pricing-workload-select" value={workload} disabled={busy} onChange={(w) => setWorkload(w as WorkloadPreset)} className={CLS_SEL} options={WORKLOADS} />
          {mode === "live" ? (
            <OptSel ariaLabel="AWS Profile" testId="pricing-profile-select" value={profile} disabled={busy} className={CLS_SEL} onChange={setProfile} options={[["", "Default chain"], ...profiles.map((p) => [p, p] as const)]} />
          ) : null}
          <input type="number" min="0" placeholder="Budget $/mo" aria-label="Budget ($/mo)" data-testid="pricing-budget-input" value={budget} onChange={(e) => setBudget(e.target.value)} className="p2a-ctl w-24" />
          {document && document.pages.length > 0 ? (
            <OptSel ariaLabel="Pricing Page" testId="pricing-page-select" value={effectivePageId ?? ""} disabled={busy} onChange={(id) => { setLocalPageId(id); onSelectPage?.(id); }} className={CLS_SEL} options={document.pages.map((p) => [p.id, p.name] as const)} />
          ) : null}
          {api.syncOfficialPricing ? (
            <><button type="button" data-testid="pricing-sync-btn" disabled={busy} onClick={() => handleSyncPrices()} className="p2a-btn-card">Sync Prices</button><button type="button" data-testid="pricing-sync-all-btn" disabled={busy} onClick={() => handleSyncPrices(true)} className="p2a-btn-card">Sync All</button></>
          ) : null}
          {mode === "live" ? (
            <button type="button" data-testid="pricing-force-refresh-btn" disabled={busy || !api.estimatePricingLive} onClick={() => void runBusy(() => fetchPricing("live", region, effectivePageId, workload, profile, validBudget, false, true).then(() => undefined))} className="p2a-btn-card">Refresh</button>
          ) : null}
          <button type="button" data-testid="pricing-recalc-btn" disabled={busy || !hasDraftEdits} onClick={handleRecalculateWhatIf} className="p2a-btn-amber">
            Run What-If
          </button>
          {api.applyTopologyPatch && document && hasDraftEdits ? (
            <button type="button" data-testid="pricing-save-all-btn" disabled={busy} onClick={() => handleSavePricingIds(Object.keys(drafts))} className="p2a-btn-navy">
              <IcoCheck className="h-3.5 w-3.5" /> Save All Pricing Edits
            </button>
          ) : null}
          {whatIfActive || hasDraftEdits ? (
            <button type="button" disabled={busy} onClick={() => void runBusy(() => fetchPricing(mode, region, effectivePageId, workload, profile, validBudget).then(() => undefined))} className={CLS_SEL}>Reset</button>
          ) : null}
          <button type="button" data-testid="pricing-export-csv-btn" onClick={handleExportCsv} className="p2a-btn-card">
            <IcoDownload className="h-3.5 w-3.5" /> CSV
          </button>
          <JsonDownloadBtn filename={`${docId}.pricing.json`} data={report} ariaLabel="Download Report JSON" />
        </div>
      </div>

      {error ? <div className="p2a-badge-danger mb-3 rounded border px-3 py-2 text-xs">{error}</div> : null}
      {notice ? <div data-testid="pricing-notice" className="p2a-badge-success mb-3 rounded border px-3 py-2 text-xs">{notice}</div> : null}
      <div className="mb-3"><BudgetEstimateBanner evaluation={report.budget_evaluation} /></div>

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        {([["Min", report.total_monthly_usd_min], ["Estimated Monthly", report.total_monthly_usd_est], ["Max", report.total_monthly_usd_max]] as const).map(([lbl, val]) => (
          <MetricCard key={lbl} label={`${lbl} (${report.currency})`} value={`$${val.toFixed(2)}`} />
        ))}
      </div>

      <div className="p2a-card overflow-x-auto rounded-xl border">
        <table className="w-full text-left text-xs">
          <thead className="border-b p2a-bdr p2a-bg-ch p2a-sub">
            <tr>
              {["Node", "Service", "Source", "SKU (What-If)", "Qty"].map((h) => <th key={h} className={CLS_TD}>{h}</th>)}
              <th className={`${CLS_TD} text-right`}>Est / mo</th>
              <th className={CLS_TD}>Formula / Assumption</th>
              <th className={`${CLS_TD} text-right`}>Persist</th>
            </tr>
          </thead>
          <tbody className="text-xs">
            {report.line_items.map((item) => {
              const draft = drafts[item.node_id];
              const skuVal = draft?.sku ?? item.sku ?? "";
              const qtyVal = draft?.quantity ?? (item.quantity != null ? String(item.quantity) : "1");
              const isUnknown = Boolean(item.unknown_sku || unknownSet.has(item.node_id));
              const key = item.service_key.toLowerCase();
              const hintList = skuHints[item.service_key] ?? Object.entries(skuHints).find(([k]) => key.includes(k))?.[1] ?? [];
              const listId = hintList.length > 0 ? `sku-${item.node_id}` : undefined;
              const basis = item.price_basis ? BASIS_LABEL[item.price_basis] ?? item.price_basis : null;
              const formula = item.formula_breakdown || item.assumption;
              return (
                <tr key={item.node_id} className="border-t p2a-bdr-s p2a-hov">
                  <td className={`${CLS_TD} font-medium`}>{item.label}</td>
                  <td className={`${CLS_TD} font-mono p2a-sub`}>{item.service_key}</td>
                  <td className={CLS_TD}>
                    {basis ? <span data-testid={`pricing-basis-${item.node_id}`} className="rounded border px-1.5 py-0.5 p2a-xs">{basis}</span> : null}
                  </td>
                  <td className="px-3 py-1.5">
                    <input list={listId} aria-label={`SKU for ${item.node_id}`} data-testid={`pricing-sku-${item.node_id}`} value={skuVal} placeholder={hintList[0] ?? "default"} onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: e.target.value, quantity: qtyVal } }))} className="p2a-input w-28 rounded border px-1.5 py-0.5 font-mono p2a-sm" />
                    {listId ? <datalist id={listId}>{hintList.map((h) => <option key={h} value={h} />)}</datalist> : null}
                  </td>
                  <td className="px-3 py-1.5">
                    <input type="number" min="0" max="1000000" step="any" aria-label={`Quantity for ${item.node_id}`} data-testid={`pricing-qty-${item.node_id}`} value={qtyVal} onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: skuVal, quantity: e.target.value } }))} className="p2a-input w-16 rounded border px-1.5 py-0.5 text-right font-mono p2a-sm" />
                  </td>
                  <td className={`${CLS_TD} text-right font-mono font-semibold`}>
                    {isUnknown ? <span data-testid={`pricing-unknown-badge-${item.node_id}`} className="p2a-badge-danger rounded border px-1.5 py-0.5 p2a-xs">Unknown SKU</span> : `$${item.monthly_usd_est.toFixed(2)}`}
                  </td>
                  <td className={`${CLS_TD} p2a-muted`}>{formula}</td>
                  <td className="px-3 py-1.5 text-right">
                    {api.applyTopologyPatch && document ? (
                      <button type="button" data-testid={`pricing-save-${item.node_id}`} disabled={busy || !draft} onClick={() => handleSavePricingIds([item.node_id])} className="p2a-btn-card p2a-xs">
                        <IcoCheck className="h-3 w-3" /> Save
                      </button>
                    ) : null}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      {report.unknown_sku_node_ids && report.unknown_sku_node_ids.length > 0 ? (
        <div data-testid="pricing-unknown-skus" className="p2a-badge-danger mt-3 rounded-lg border p-3 text-xs">
          <strong>Unknown SKUs ({report.unknown_sku_node_ids.length}, not priced as $0):</strong> {report.unknown_sku_node_ids.join(", ")}
        </div>
      ) : null}

      {report.unpriced_node_ids.length > 0 ? (
        <div data-testid="pricing-unpriced-nodes" className="p2a-btn-accent mt-3 rounded-lg border p-3 text-xs">
          <strong>Unpriced nodes ({report.unpriced_node_ids.length}):</strong> {report.unpriced_node_ids.join(", ")}
        </div>
      ) : null}
    </div>
  );
};

export default PricingWorkbenchView;
