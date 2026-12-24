import React, { useEffect, useMemo, useRef, useState } from "react";

import type { DocumentApiPort, WorkbenchApiPort } from "../../../api/client";
import type {
  ArchitectureDocument,
  PricingReport,
  PricingWhatIfOverride,
  TopologyOperationPayload,
  WorkloadPreset
} from "../../../api/types";
import { makeTopologyPatch } from "../../../canvas/patches/topologyPatchBuilder";
import { DismissibleBanner } from "../../shell/DismissibleBanner";
import { PricingTable } from "./PricingTable";
import { PricingToolbar } from "./PricingToolbar";
import {
  BUDGET_DEBOUNCE_MS,
  ERR_PRICING_QTY,
  exportPricingReportCsv,
  parseBudgetVal,
  parsePricingQty,
  pricingCacheKey
} from "./pricingHelpers";
import {
  BudgetEstimateBanner,
  EmptyWorkbenchNotice,
  errMsg,
  MetricCard,
  useWorkbenchTask,
  WorkbenchError
} from "../WorkbenchShared";

export interface PricingViewProps {
  api: WorkbenchApiPort & Partial<Pick<DocumentApiPort, "applyTopologyPatch">>;
  docId: string;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  cachedPricing?: { key: string; report: PricingReport } | null;
  onCachePricing?: (entry: { key: string; report: PricingReport }) => void;
  onSelectPage?: (pageId: string) => void;
  onDocMutated?: () => Promise<void> | void;
  onPricingSynced?: () => void;
}

export const PricingWorkbenchView: React.FC<PricingViewProps> = ({
  api,
  docId,
  activePageId,
  document,
  cachedPricing,
  onCachePricing,
  onSelectPage,
  onDocMutated,
  onPricingSynced
}) => {
  const [region, setRegion] = useState("us-east-1");
  const [mode, setMode] = useState<"offline" | "live">("offline");
  const [workload, setWorkload] = useState<WorkloadPreset>("production");
  const [profile, setProfile] = useState("");
  const [profiles, setProfiles] = useState<string[]>([]);
  const [skuHints, setSkuHints] = useState<Record<string, string[]>>({});
  const [liveMeta, setLiveMeta] = useState<{ quoted: number; fallback: number } | null>(null);
  const [budget, setBudget] = useState("");
  const [debouncedBudget, setDebouncedBudget] = useState("");
  const [localPageId, setLocalPageId] = useState(activePageId ?? "");
  const [report, setReport] = useState<PricingReport | null>(cachedPricing?.report ?? null);
  const [drafts, setDrafts] = useState<Record<string, { sku?: string; quantity?: string }>>({});
  const [whatIfActive, setWhatIfActive] = useState(false);
  const [autoSyncState, setAutoSyncState] = useState<"idle" | "syncing" | "offline">("idle");
  const [hiddenBanners, setHiddenBanners] = useState<{ unknown?: boolean; unpriced?: boolean }>({});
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
    setAutoSyncState("idle");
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
  const validBudget = parseBudgetVal(debouncedBudget);
  const immediateBudget = parseBudgetVal(budget);
  const docRev = document?.document_revision ?? 0;

  useEffect(() => {
    const t = setTimeout(() => setDebouncedBudget(budget), BUDGET_DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [budget]);

  useEffect(() => {
    setAutoSyncState("idle");
  }, [docId, docRev, region]);

  useEffect(() => {
    setHiddenBanners({});
  }, [report]);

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
      onCachePricing?.({
        key: pricingCacheKey(docId, docRev, targetMode, targetProfile, targetRegion, targetPageId, b, targetWorkload),
        report: r
      });
      setDrafts({});
      setWhatIfActive(false);
      return r;
    });
  };

  useEffect(() => {
    if (!docId) return undefined;
    const key = pricingCacheKey(docId, docRev, mode, profile, region, effectivePageId, validBudget, workload);
    if (cachedPricing && cachedPricing.key === key) {
      setReport(cachedPricing.report);
      if (mode === "offline") setLiveMeta(null);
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
  const latestRef = useRef({ mode, docId, docRev, region, effectivePageId, workload, validBudget, dirty: false, onPricingSynced });
  const autoSyncedRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    latestRef.current = { mode, docId, docRev, region, effectivePageId, workload, validBudget, dirty: hasDraftEdits || whatIfActive, onPricingSynced };
  }, [mode, docId, docRev, region, effectivePageId, workload, validBudget, hasDraftEdits, whatIfActive, onPricingSynced]);

  useEffect(() => {
    if (mode !== "offline" || !api.syncOfficialPricing || !docId || !report) return;
    if (report.document_id !== docId || report.region !== region) return;
    if (!report.line_items.some((i) => i.price_basis === "embedded_official_snapshot")) return;
    const syncKey = `${docId}:${docRev}:${region}`;
    if (autoSyncedRef.current.has(syncKey)) return;
    autoSyncedRef.current.add(syncKey);
    const syncFn = api.syncOfficialPricing;
    setAutoSyncState("syncing");
    const isCurrent = () => {
      const c = latestRef.current;
      return c.mode === "offline" && c.docId === docId && c.docRev === docRev && c.region === region;
    };
    void syncFn({ regions: [region], document_id: docId, only_missing: true })
      .then((res) => {
        if (!res?.unchanged) latestRef.current.onPricingSynced?.();
        if (!isCurrent()) return;
        setAutoSyncState("idle");
        if (res?.unchanged || latestRef.current.dirty) return;
        const cur = latestRef.current;
        return api
          .getPricingReport(docId, { region, pageId: cur.effectivePageId, budget: cur.validBudget, workloadPreset: cur.workload })
          .then((fresh) => {
            const after = latestRef.current;
            if (!isCurrent() || after.dirty) return;
            setReport(fresh);
            onCachePricing?.({
              key: pricingCacheKey(docId, docRev, "offline", "", region, after.effectivePageId, after.validBudget, after.workload),
              report: fresh
            });
          });
      })
      .catch(() => {
        if (isCurrent()) setAutoSyncState("offline");
      });
  }, [api, docId, docRev, mode, region, report, onCachePricing]);

  const buildOverrides = (): Record<string, PricingWhatIfOverride> | null => {
    const overrides: Record<string, PricingWhatIfOverride> = {};
    for (const [nodeId, cell] of Object.entries(drafts)) {
      const qty = cell.quantity !== undefined ? parsePricingQty(cell.quantity) : undefined;
      if (qty === null) {
        setError(ERR_PRICING_QTY);
        return null;
      }
      const sku = cell.sku?.trim() ?? "";
      overrides[nodeId] = { ...(sku ? { sku } : {}), ...(qty !== undefined ? { quantity: qty } : {}) };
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
          budget: immediateBudget,
          workload_preset: workload,
          ...(profile ? { profile } : {}),
          overrides
        });
        setLiveMeta({ quoted: res.live_quoted_nodes.length, fallback: res.fallback_nodes.length });
        setReport(res.pricing);
      } else {
        setReport(await api.estimatePricingWhatIf(docId, { region, page_id: effectivePageId, budget: immediateBudget, workload_preset: workload, overrides }));
      }
      setWhatIfActive(true);
    });
  };

  const handleSyncPrices = () => {
    const syncFn = api.syncOfficialPricing;
    if (!syncFn) return;
    setAutoSyncState("idle");
    void runBusy(async () => {
      const res = await syncFn({ regions: [region], document_id: docId });
      if (!res?.unchanged) latestRef.current.onPricingSynced?.();
      const warns = [...(res.warnings ?? []), ...(res.failed_services ?? []).map((s) => `failed: ${s}`)];
      setNotice(`Synced ${res.sku_count} SKUs (${res.service_count} services, ${res.publication_date}).${warns.length ? ` ${warns.join("; ")}` : ""}`);
      await fetchPricing(mode, region, effectivePageId, workload, profile, immediateBudget, true, true).then(() => undefined);
    });
  };

  const handleSavePricingIds = (targetIds: string[]) => {
    if (!api.applyTopologyPatch || !document || targetIds.length === 0) return;
    const ops: TopologyOperationPayload[] = [];
    for (const nodeId of targetIds) {
      const cell = drafts[nodeId];
      const line = report?.line_items.find((l) => l.node_id === nodeId);
      const docNode = document.pages.flatMap((p) => p.topology.nodes).find((n) => n.id === nodeId);
      const sku = (cell?.sku !== undefined ? cell.sku : docNode?.pricing?.sku ?? "").trim();
      const qty = parsePricingQty(cell?.quantity ?? (line?.quantity != null ? String(line.quantity) : ""));
      if (qty === null) return setError(ERR_PRICING_QTY);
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

  if (!docId) return <EmptyWorkbenchNotice title="Offline AWS Cost Estimator" />;
  if (!report && error) return <WorkbenchError message={error} onDismiss={() => setError(null)} />;
  if (!report) return <div className="p-6 text-sm p2a-muted">Calculating AWS pricing...</div>;

  return (
    <div className="p2a-view">
      <PricingToolbar
        docId={docId}
        report={report}
        document={document}
        effectivePageId={effectivePageId}
        mode={mode}
        region={region}
        workload={workload}
        profile={profile}
        profiles={profiles}
        budget={budget}
        autoSyncState={autoSyncState}
        whatIfActive={whatIfActive}
        hasDraftEdits={hasDraftEdits}
        liveMeta={liveMeta}
        busy={busy}
        canSync={Boolean(api.syncOfficialPricing)}
        canLive={Boolean(api.estimatePricingLive)}
        canApplyPatch={Boolean(api.applyTopologyPatch && document)}
        onModeChange={setMode}
        onRegionChange={setRegion}
        onWorkloadChange={setWorkload}
        onProfileChange={setProfile}
        onBudgetChange={setBudget}
        onPageChange={(id) => { setLocalPageId(id); onSelectPage?.(id); }}
        onSyncPrices={handleSyncPrices}
        onForceRefresh={() => void runBusy(() => fetchPricing("live", region, effectivePageId, workload, profile, immediateBudget, false, true).then(() => undefined))}
        onExportCsv={() => exportPricingReportCsv(docId, report)}
        onRecalculateWhatIf={handleRecalculateWhatIf}
        onSaveAll={() => handleSavePricingIds(Object.keys(drafts))}
        onReset={() => void runBusy(() => fetchPricing(mode, region, effectivePageId, workload, profile, immediateBudget).then(() => undefined))}
      />

      {error ? <DismissibleBanner tone="danger" className="mb-3" onDismiss={() => setError(null)}>{error}</DismissibleBanner> : null}
      {notice ? <DismissibleBanner tone="success" testId="pricing-notice" className="mb-3" onDismiss={() => setNotice(null)}>{notice}</DismissibleBanner> : null}
      <div className="mb-3"><BudgetEstimateBanner evaluation={report.budget_evaluation} /></div>

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        {([["Min", report.total_monthly_usd_min], ["Estimated Monthly", report.total_monthly_usd_est], ["Max", report.total_monthly_usd_max]] as const).map(([lbl, val]) => (
          <MetricCard key={lbl} label={`${lbl} (${report.currency})`} value={`$${val.toFixed(2)}`} />
        ))}
      </div>

      <PricingTable
        report={report}
        skuHints={skuHints}
        drafts={drafts}
        busy={busy}
        canPersistNode={Boolean(api.applyTopologyPatch && document)}
        onDraftChange={(nodeId, cell) => setDrafts((prev) => ({ ...prev, [nodeId]: cell }))}
        onSaveNode={(nodeId) => handleSavePricingIds([nodeId])}
      />

      {report.unknown_sku_node_ids && report.unknown_sku_node_ids.length > 0 && !hiddenBanners.unknown ? (
        <DismissibleBanner tone="danger" testId="pricing-unknown-skus" className="mt-3 p-3" onDismiss={() => setHiddenBanners((p) => ({ ...p, unknown: true }))}>
          <strong>Unknown SKUs ({report.unknown_sku_node_ids.length}, not priced as $0):</strong> {report.unknown_sku_node_ids.join(", ")}
        </DismissibleBanner>
      ) : null}

      {report.unpriced_node_ids.length > 0 && !hiddenBanners.unpriced ? (
        <DismissibleBanner tone="warning" testId="pricing-unpriced-nodes" className="mt-3 p-3" onDismiss={() => setHiddenBanners((p) => ({ ...p, unpriced: true }))}>
          <strong>Unpriced nodes ({report.unpriced_node_ids.length}):</strong> {report.unpriced_node_ids.join(", ")}
        </DismissibleBanner>
      ) : null}
    </div>
  );
};

export default PricingWorkbenchView;
