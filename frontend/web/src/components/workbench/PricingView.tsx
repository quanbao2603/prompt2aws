import React, { useEffect, useMemo, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { DocumentApiPort, WorkbenchApiPort } from "../../api/client";
import type { ArchitectureDocument, PricingReport, PricingWhatIfOverride, TopologyOperationPayload } from "../../api/types";
import { makeTopologyPatch } from "../../canvas/topologyPatchBuilder";
import { IcoCheck, IcoDownload } from "../SvgIcon";
import { BudgetEstimateBanner, EmptyWorkbenchNotice, errMsg, JsonDownloadBtn, MetricCard, OptSel, useWorkbenchTask, WorkbenchError } from "./WorkbenchShared";

const REGIONS = "us-east-1,us-east-2,us-west-1,us-west-2,eu-central-1,eu-west-1,eu-west-2,ap-south-1,ap-northeast-1,ap-southeast-1,ap-southeast-2,ca-central-1".split(",");
const SKU_HINTS = "ec2:t3.micro,t3.small,t3.medium,m6i.large|rds:db.t3.micro,db.t3.medium,db.r6g.large|elasticache:cache.t3.micro,cache.r6g.large|ecs:0.25vCPU-0.5GB,1vCPU-2GB|lambda:128MB,512MB,1024MB"
  .split("|")
  .map((s) => { const [k, v] = s.split(":"); return [k, v.split(",")] as const; });
const csvCell = (v: unknown) => `"${String(v ?? "").replace(/"/g, "\"\"")}"`;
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
  api, docId, activePageId, document, cachedPricing, onCachePricing, onSelectPage, onDocMutated
}) => {
  const [region, setRegion] = useState("us-east-1");
  const [budget, setBudget] = useState("");
  const [localPageId, setLocalPageId] = useState(activePageId ?? "");
  const [report, setReport] = useState<PricingReport | null>(cachedPricing?.report ?? null);
  const [drafts, setDrafts] = useState<Record<string, { sku: string; quantity: string }>>({});
  const [whatIfActive, setWhatIfActive] = useState(false);
  const { busy, error, setError, notice, setNotice, run: runBusy } = useWorkbenchTask();

  useEffect(() => {
    setLocalPageId(activePageId ?? document?.pages[0]?.id ?? "");
  }, [activePageId, document?.pages]);

  const effectivePageId = localPageId || activePageId || document?.pages[0]?.id || undefined;
  const parsedBudget = budget.trim() ? Number(budget) : undefined;
  const validBudget = parsedBudget !== undefined && Number.isFinite(parsedBudget) && parsedBudget >= 0 ? parsedBudget : undefined;
  const docRev = document?.document_revision ?? 0;

  const fetchPricing = (targetRegion: string, targetPageId?: string, b?: number, keepNotice = false) => {
    setError(null);
    if (!keepNotice) setNotice(null);
    return api.getPricingReport(docId, { region: targetRegion, pageId: targetPageId, budget: b }).then((r) => {
      setReport(r);
      onCachePricing?.({ key: `${docId}:${docRev}:${targetRegion}:${targetPageId ?? ""}:${b ?? ""}`, report: r });
      setDrafts({});
      setWhatIfActive(false);
      return r;
    });
  };

  useEffect(() => {
    if (!docId) return undefined;
    const key = `${docId}:${docRev}:${region}:${effectivePageId ?? ""}:${validBudget ?? ""}`;
    if (cachedPricing && cachedPricing.key === key) { setReport(cachedPricing.report); return undefined; }
    let active = true;
    void fetchPricing(region, effectivePageId, validBudget, true).then(
      (r) => { if (active && r.region) setRegion(r.region); },
      (err: unknown) => active && setError(errMsg(err))
    );
    return () => { active = false; };
  }, [api, docId, docRev, effectivePageId, region, validBudget, cachedPricing, onCachePricing]);

  const hasDraftEdits = useMemo(() => Object.keys(drafts).length > 0, [drafts]);
  const unknownSet = useMemo(() => new Set(report?.unknown_sku_node_ids ?? []), [report?.unknown_sku_node_ids]);

  const parseQty = (raw: string): number | undefined | null => {
    const t = raw.trim();
    if (!t) return undefined;
    const n = Number(t);
    return !Number.isFinite(n) || n < 0 || n > 1_000_000 ? null : n;
  };

  const handleRecalculateWhatIf = () => {
    const overrides: Record<string, PricingWhatIfOverride> = {};
    for (const [nodeId, cell] of Object.entries(drafts)) {
      const qty = parseQty(cell.quantity);
      if (qty === null) return setError(ERR_QTY);
      overrides[nodeId] = {
        ...(cell.sku.trim() ? { sku: cell.sku.trim() } : {}),
        ...(qty !== undefined ? { quantity: qty } : {})
      };
    }
    void runBusy(async () => {
      setReport(await api.estimatePricingWhatIf(docId, { region, page_id: effectivePageId, budget: validBudget, overrides }));
      setWhatIfActive(true);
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
    const hdr = ["node_id", "label", "service_key", "sku", "quantity", "unit_monthly_usd", "monthly_usd_est", "assumption"].join(",");
    const rows = report.line_items.map((i) =>
      [i.node_id, i.label, i.service_key, i.sku ?? "", i.quantity ?? 1, i.unit_monthly_usd ?? "", i.monthly_usd_est.toFixed(2), i.assumption].map(csvCell).join(",")
    );
    downloadTextFile(`${docId}.pricing.csv`, [hdr, ...rows].join("\n"), "text/csv;charset=utf-8");
  };

  if (!docId) return <EmptyWorkbenchNotice title="Offline AWS Cost Estimator" />;
  if (!report && error) return <WorkbenchError message={error} />;
  if (!report) return <div className="p-6 text-sm p2a-muted">Calculating offline AWS pricing...</div>;

  return (
    <div className="p2a-view">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="flex items-center gap-2 text-sm font-bold">
              <span className="font-bold p2a-aws">$</span>
              Offline Monthly AWS Cost Estimate
            </h2>
            {whatIfActive || hasDraftEdits ? (
              <span data-testid="pricing-whatif-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 p2a-xs font-semibold">
                What-if (unsaved)
              </span>
            ) : null}
          </div>
          <p className="text-xs p2a-muted">
            {report.region} · {report.effective_date} · {report.price_source} · {report.confidence}
            {effectivePageId ? ` · ${effectivePageId}` : ""}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <OptSel ariaLabel="Pricing Region" testId="pricing-region-select" value={region} disabled={busy} onChange={(r) => { setRegion(r); void runBusy(() => fetchPricing(r, effectivePageId, validBudget).then(() => undefined)); }} className={CLS_SEL} options={REGIONS} />
          <input type="number" min="0" placeholder="Budget $/mo" aria-label="Budget ($/mo)" data-testid="pricing-budget-input" value={budget} onChange={(e) => setBudget(e.target.value)} className="p2a-ctl w-24" />
          {document && document.pages.length > 0 ? (
            <OptSel ariaLabel="Pricing Page" testId="pricing-page-select" value={effectivePageId ?? ""} disabled={busy} onChange={(id) => { setLocalPageId(id); onSelectPage?.(id); }} className={CLS_SEL} options={document.pages.map((p) => [p.id, p.name] as const)} />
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
            <button type="button" disabled={busy} onClick={() => void runBusy(() => fetchPricing(region, effectivePageId, validBudget).then(() => undefined))} className={CLS_SEL}>Reset</button>
          ) : null}
          <button type="button" data-testid="pricing-export-csv-btn" onClick={handleExportCsv} className="p2a-btn-card">
            <IcoDownload className="h-3.5 w-3.5" /> CSV
          </button>
          <JsonDownloadBtn filename={`${docId}.pricing.json`} data={report} ariaLabel="Download Report JSON" />
        </div>
      </div>

      {error ? <div className="p2a-badge-danger mb-3 rounded border px-3 py-2 text-xs">{error}</div> : null}
      {notice ? <div className="p2a-badge-success mb-3 rounded border px-3 py-2 text-xs">{notice}</div> : null}
      <div className="mb-3"><BudgetEstimateBanner evaluation={report.budget_evaluation} /></div>

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        {([
          ["Min", report.total_monthly_usd_min],
          ["Estimated Monthly", report.total_monthly_usd_est],
          ["Max", report.total_monthly_usd_max]
        ] as const).map(([lbl, val]) => (
          <MetricCard key={lbl} label={`${lbl} (${report.currency})`} value={`$${val.toFixed(2)}`} />
        ))}
      </div>

      <div className="p2a-card overflow-x-auto rounded-xl border">
        <table className="w-full text-left text-xs">
          <thead className="border-b p2a-bdr p2a-bg-ch p2a-sub">
            <tr>
              {["Node", "Service", "SKU (What-If)", "Qty"].map((h) => <th key={h} className={CLS_TD}>{h}</th>)}
              <th className={`${CLS_TD} text-right`}>Est / mo</th>
              <th className={CLS_TD}>Assumption</th>
              <th className={`${CLS_TD} text-right`}>Persist</th>
            </tr>
          </thead>
          <tbody className="text-xs">
            {report.line_items.map((item) => {
              const draft = drafts[item.node_id];
              const skuVal = draft?.sku ?? item.sku ?? "";
              const qtyVal = draft?.quantity ?? (item.quantity != null ? String(item.quantity) : "1");
              const isUnknown = Boolean(item.unknown_sku || unknownSet.has(item.node_id));
              const hintPair = SKU_HINTS.find(([s]) => item.service_key.toLowerCase().includes(s));
              return (
                <tr key={item.node_id} className="border-t p2a-bdr-s p2a-hov">
                  <td className={`${CLS_TD} font-medium`}>{item.label}</td>
                  <td className={`${CLS_TD} font-mono p2a-sub`}>{item.service_key}</td>
                  <td className="px-3 py-1.5">
                    <input list={hintPair ? `sku-${hintPair[0]}` : undefined} aria-label={`SKU for ${item.node_id}`} data-testid={`pricing-sku-${item.node_id}`} value={skuVal} placeholder={hintPair?.[1][0] ?? "default"} onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: e.target.value, quantity: qtyVal } }))} className="p2a-input w-28 rounded border px-1.5 py-0.5 font-mono p2a-sm" />
                  </td>
                  <td className="px-3 py-1.5">
                    <input type="number" min="0" max="1000000" step="any" aria-label={`Quantity for ${item.node_id}`} data-testid={`pricing-qty-${item.node_id}`} value={qtyVal} onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: skuVal, quantity: e.target.value } }))} className="p2a-input w-16 rounded border px-1.5 py-0.5 text-right font-mono p2a-sm" />
                  </td>
                  <td className={`${CLS_TD} text-right font-mono font-semibold`}>
                    {isUnknown ? <span data-testid={`pricing-unknown-badge-${item.node_id}`} className="p2a-badge-danger rounded border px-1.5 py-0.5 p2a-xs">Unknown SKU</span> : `$${item.monthly_usd_est.toFixed(2)}`}
                  </td>
                  <td className={`${CLS_TD} p2a-muted`}>{item.assumption}</td>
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
      {SKU_HINTS.map(([k, list]) => <datalist key={k} id={`sku-${k}`}>{list.map((h) => <option key={h} value={h} />)}</datalist>)}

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
