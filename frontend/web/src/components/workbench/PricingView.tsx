import React, { useEffect, useMemo, useState } from "react";
import { DollarSign, Download, Save } from "lucide-react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { DocumentApiPort, WorkbenchApiPort } from "../../api/client";
import type { ArchitectureDocument, PricingReport, PricingWhatIfOverride } from "../../api/types";
import { EmptyWorkbenchNotice, WorkbenchError } from "./WorkbenchShared";

const REGIONS = ["us-east-1", "us-west-2", "eu-west-1", "ap-southeast-1", "ap-northeast-1"] as const;
const CLS_SEL = "p2a-input h-7 rounded border px-2 text-xs";
const CLS_TD = "px-3 py-2";
const ERR_QTY = "PRICING_INVALID_QUANTITY: Quantity must be 0..1,000,000.";

export interface PricingViewProps {
  api: WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;
  docId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
}

export const PricingWorkbenchView: React.FC<PricingViewProps> = ({
  api, docId, activePageId, document, onSelectPage, onDocMutated
}) => {
  const [region, setRegion] = useState("us-east-1");
  const [localPageId, setLocalPageId] = useState(activePageId ?? "");
  const [report, setReport] = useState<PricingReport | null>(null);
  const [drafts, setDrafts] = useState<Record<string, { sku: string; quantity: string }>>({});
  const [whatIfActive, setWhatIfActive] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setLocalPageId(activePageId ?? document?.pages[0]?.id ?? "");
  }, [activePageId, document?.pages]);

  const effectivePageId = localPageId || activePageId || document?.pages[0]?.id || undefined;

  const loadBaseline = async (targetRegion: string, targetPageId?: string) => {
    setError(null);
    setNotice(null);
    const r = await api.getPricingReport(docId, { region: targetRegion, pageId: targetPageId });
    setReport(r);
    setDrafts({});
    setWhatIfActive(false);
  };

  useEffect(() => {
    if (!docId) return undefined;
    let active = true;
    setError(null);
    void api.getPricingReport(docId, { region, pageId: effectivePageId }).then(
      (r) => {
        if (!active) return;
        setReport(r);
        if (r.region) setRegion(r.region);
        setDrafts({});
        setWhatIfActive(false);
      },
      (err: unknown) => active && setError(err instanceof Error ? err.message : String(err))
    );
    return () => { active = false; };
  }, [api, docId, effectivePageId]);

  const hasDraftEdits = useMemo(() => Object.keys(drafts).length > 0, [drafts]);
  const unknownSet = useMemo(() => new Set(report?.unknown_sku_node_ids ?? []), [report?.unknown_sku_node_ids]);

  const parseQty = (raw: string): number | undefined | null => {
    const t = raw.trim();
    if (!t) return undefined;
    const n = Number(t);
    return !Number.isFinite(n) || n < 0 || n > 1_000_000 ? null : n;
  };

  const runBusy = async (fn: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try { await fn(); } catch (err) { setError(err instanceof Error ? err.message : String(err)); } finally { setBusy(false); }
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
      setReport(await api.estimatePricingWhatIf(docId, { region, page_id: effectivePageId, overrides }));
      setWhatIfActive(true);
    });
  };

  const handleSaveNodePricing = (nodeId: string) => {
    if (!api.applyTopologyPatch || !document) return;
    const cell = drafts[nodeId];
    const line = report?.line_items.find((l) => l.node_id === nodeId);
    const sku = (cell?.sku ?? line?.sku ?? "").trim();
    const qty = parseQty(cell?.quantity ?? (line?.quantity != null ? String(line.quantity) : ""));
    if (qty === null) return setError(ERR_QTY);
    const targetPage = effectivePageId ?? document.pages[0]?.id ?? "page_1";
    void runBusy(async () => {
      await api.applyTopologyPatch!(docId, {
        expected_document_revision: document.document_revision,
        patch: {
          patch_kind: "topology",
          patch_version: 1,
          target_page_id: targetPage,
          base_topology_fingerprint: report?.topology_fingerprint ?? "",
          summary: `Update pricing for ${nodeId}`,
          source: { actor: "canvas", request_id: `web-price-${Date.now()}` },
          operations: [{ op: "update_node", id: nodeId, changes: { pricing: { region, ...(sku ? { sku } : {}), ...(qty !== undefined ? { quantity: qty } : {}) } } }]
        }
      });
      setDrafts((prev) => { const n = { ...prev }; delete n[nodeId]; return n; });
      setNotice(`Saved pricing for "${nodeId}" to diagram.`);
      await onDocMutated?.();
    });
  };

  if (!docId) return <EmptyWorkbenchNotice title="Offline AWS Cost Estimator" />;
  if (!report && error) return <WorkbenchError message={error} />;
  if (!report) return <div className="p-6 text-sm text-[var(--p2a-text-muted)]">Calculating offline AWS pricing...</div>;

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-[var(--p2a-surface-subtle)] p-5 text-[var(--p2a-text)]">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h2 className="flex items-center gap-2 text-base font-bold">
              <DollarSign className="h-4 w-4 text-[#FF9900]" />
              Offline Monthly AWS Cost Estimate
            </h2>
            {whatIfActive || hasDraftEdits ? (
              <span data-testid="pricing-whatif-badge" className="p2a-btn-accent rounded-full border px-2 py-0.5 text-[10px] font-semibold">
                What-if (not saved to diagram)
              </span>
            ) : null}
          </div>
          <p className="text-xs text-[var(--p2a-text-muted)]">
            Region: <strong>{report.region}</strong> · Snapshot: {report.effective_date} · Source: {report.price_source} · Confidence: {report.confidence}
            {effectivePageId ? ` · Page: ${effectivePageId}` : ""}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <select aria-label="Pricing Region" data-testid="pricing-region-select" value={region} disabled={busy} onChange={(e) => { setRegion(e.target.value); void runBusy(() => loadBaseline(e.target.value, effectivePageId)); }} className={CLS_SEL}>
            {REGIONS.map((r) => <option key={r} value={r} className="p2a-option">{r}</option>)}
          </select>
          {document && document.pages.length > 0 ? (
            <select aria-label="Pricing Page" data-testid="pricing-page-select" value={effectivePageId ?? ""} disabled={busy} onChange={(e) => { setLocalPageId(e.target.value); onSelectPage?.(e.target.value); }} className={CLS_SEL}>
              {document.pages.map((p) => <option key={p.id} value={p.id} className="p2a-option">{p.name}</option>)}
            </select>
          ) : null}
          <button type="button" data-testid="pricing-recalc-btn" disabled={busy || !hasDraftEdits} onClick={handleRecalculateWhatIf} className="rounded bg-[#FF9900] px-2.5 py-1 text-xs font-semibold text-slate-950 disabled:opacity-40">
            Run What-If
          </button>
          {whatIfActive || hasDraftEdits ? (
            <button type="button" disabled={busy} onClick={() => void runBusy(() => loadBaseline(region, effectivePageId))} className={CLS_SEL}>Reset</button>
          ) : null}
          <button type="button" aria-label="Download Report JSON" onClick={() => downloadTextFile(`${docId}.pricing.json`, JSON.stringify(report, null, 2), "application/json;charset=utf-8")} className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1 text-xs font-semibold text-white">
            <Download className="h-3.5 w-3.5" /> JSON
          </button>
        </div>
      </div>

      {error ? <div className="p2a-badge-danger mb-3 rounded border px-3 py-2 text-xs">{error}</div> : null}
      {notice ? <div className="p2a-badge-success mb-3 rounded border px-3 py-2 text-xs">{notice}</div> : null}

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        {([
          [`Monthly Min (${report.currency})`, report.total_monthly_usd_min, false],
          [`Estimated Monthly (${report.currency})`, report.total_monthly_usd_est, true],
          [`Monthly Max (${report.currency})`, report.total_monthly_usd_max, false]
        ] as const).map(([lbl, val, accent]) => (
          <div key={lbl} className={`p2a-card rounded-xl p-4 ${accent ? "border-2 border-[#FF9900]" : "border"}`}>
            <div className={`text-xs ${accent ? "font-semibold text-[var(--p2a-accent-text)]" : "text-[var(--p2a-text-muted)]"}`}>{lbl}</div>
            <div className="mt-1 text-2xl font-bold">${val.toFixed(2)}</div>
          </div>
        ))}
      </div>

      <div className="p2a-card overflow-x-auto rounded-xl border">
        <table className="w-full text-left text-xs">
          <thead className="border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-chip)] text-[var(--p2a-text-secondary)]">
            <tr>
              <th className={CLS_TD}>Node</th>
              <th className={CLS_TD}>Service</th>
              <th className={CLS_TD}>SKU (What-If)</th>
              <th className={CLS_TD}>Qty</th>
              <th className={`${CLS_TD} text-right`}>Est / mo</th>
              <th className={CLS_TD}>Assumption</th>
              <th className={`${CLS_TD} text-right`}>Persist</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--p2a-border-subtle)]">
            {report.line_items.map((item) => {
              const draft = drafts[item.node_id];
              const skuVal = draft?.sku ?? item.sku ?? "";
              const qtyVal = draft?.quantity ?? (item.quantity != null ? String(item.quantity) : "1");
              const isUnknown = Boolean(item.unknown_sku || unknownSet.has(item.node_id));
              return (
                <tr key={item.node_id} className="hover:bg-[var(--p2a-surface-hover)]">
                  <td className={`${CLS_TD} font-medium`}>{item.label}</td>
                  <td className={`${CLS_TD} font-mono text-[var(--p2a-text-secondary)]`}>{item.service_key}</td>
                  <td className="px-3 py-1.5">
                    <input aria-label={`SKU for ${item.node_id}`} data-testid={`pricing-sku-${item.node_id}`} value={skuVal} placeholder="default" onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: e.target.value, quantity: qtyVal } }))} className="p2a-input w-24 rounded border px-1.5 py-0.5 font-mono text-[11px]" />
                  </td>
                  <td className="px-3 py-1.5">
                    <input type="number" min="0" max="1000000" step="any" aria-label={`Quantity for ${item.node_id}`} data-testid={`pricing-qty-${item.node_id}`} value={qtyVal} onChange={(e) => setDrafts((p) => ({ ...p, [item.node_id]: { sku: skuVal, quantity: e.target.value } }))} className="p2a-input w-16 rounded border px-1.5 py-0.5 text-right font-mono text-[11px]" />
                  </td>
                  <td className={`${CLS_TD} text-right font-mono font-semibold`}>
                    {isUnknown ? <span data-testid={`pricing-unknown-badge-${item.node_id}`} className="p2a-badge-danger rounded border px-1.5 py-0.5 text-[10px]">Unknown SKU</span> : `$${item.monthly_usd_est.toFixed(2)}`}
                  </td>
                  <td className={`${CLS_TD} text-[var(--p2a-text-muted)]`}>{item.assumption}</td>
                  <td className="px-3 py-1.5 text-right">
                    {api.applyTopologyPatch && document ? (
                      <button type="button" data-testid={`pricing-save-${item.node_id}`} disabled={busy || !draft} onClick={() => handleSaveNodePricing(item.node_id)} className="p2a-input inline-flex items-center gap-1 rounded border px-2 py-0.5 text-[10px] font-semibold disabled:opacity-40">
                        <Save className="h-3 w-3" /> Save SKU/Qty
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
