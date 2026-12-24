import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureDocument, ArchitectureReviewBundle, FindingAutoFixPreview, HclValidationReport, LiveGovernanceReviewBundle, WorkspaceWaiversResponse } from "../../api/types";
import { IcoAlert, IcoCheck, IcoDownload, IcoRefresh, IcoShield } from "../SvgIcon";
import { PositiveNumericTextInput } from "../workbench/NumericInput";
import { BudgetEstimateBanner, EmptyWorkbenchNotice, errMsg, JsonDownloadBtn, OptSel, PageScopeSelect, useDocumentPageScope, useWorkbenchTask, WorkbenchError } from "../workbench/WorkbenchShared";
import { FindingCard } from "./FindingCard";
import {
  filterFindingsBucket,
  partitionFindings,
  reconcileFiltersForTab,
  resolveEffectiveFindingsTab,
  type FindingsViewTab
} from "./findingPresentation";
import { AwsLiveGovernancePanel } from "./AwsLiveGovernancePanel";
import { WaiverManagerPanel, type WaiverDraft } from "./WaiverManagerPanel";

const StatCard: React.FC<{ label: string; children: React.ReactNode }> = ({ label, children }) => (
  <div className="p2a-card rounded border p-2">
    <div className="p2a-xs font-semibold uppercase p2a-muted">{label}</div>
    {children}
  </div>
);

const DL_CLS = "p2a-btn-card h-7";

export interface FindingsViewProps {
  api: GovernanceApiPort & { getDiscoveryTargets?: () => Promise<{ aws_profiles?: string[] }> };
  docId: string;
  docRevision?: number;
  activePageId?: string;
  document?: ArchitectureDocument | null;
  onSelectPage?: (pageId: string) => void;
  cachedReview?: { key: string; bundle: ArchitectureReviewBundle; hclReport: HclValidationReport | null; liveResult?: LiveGovernanceReviewBundle | null } | null;
  onCacheReview?: (entry: { key: string; bundle: ArchitectureReviewBundle; hclReport: HclValidationReport | null; liveResult?: LiveGovernanceReviewBundle | null }) => void;
  onHighlightAffected: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onPreviewAutofix?: (preview: FindingAutoFixPreview) => void;
  onSendFindingToAi?: (prompt: string, affectedIds: string[]) => void;
}

const BUDGET_DEBOUNCE_MS = 300;

export const FindingsWorkbenchView: React.FC<FindingsViewProps> = ({
  api,
  docId,
  docRevision = 0,
  activePageId,
  document,
  onSelectPage,
  cachedReview,
  onCacheReview,
  onHighlightAffected,
  onJumpToCanvas,
  onPreviewAutofix,
  onSendFindingToAi
}) => {
  const pages = useMemo(() => document?.pages ?? [], [document]);
  const { isMultiPage, selectedPageId, effectivePageId, selectPageScope } = useDocumentPageScope(
    docId,
    activePageId,
    pages
  );
  const handlePageScopeChange = (next: string) => {
    selectPageScope(next);
    if (next) onSelectPage?.(next);
  };
  const switchToOwnerPageIfAllPages = useCallback(
    (ids: string[]) => {
      const firstId = ids[0];
      if (!effectivePageId && pages.length > 1 && firstId) {
        const owner = pages.find(
          (p) =>
            p.topology.nodes.some((n) => n.id === firstId) ||
            p.topology.containers.some((c) => c.id === firstId)
        );
        if (owner) onSelectPage?.(owner.id);
      }
    },
    [effectivePageId, pages, onSelectPage]
  );
  const handleHighlightAffected = (ids: string[]) => {
    switchToOwnerPageIfAllPages(ids);
    onHighlightAffected(ids);
  };
  const handleSendFindingToAi = useCallback(
    (prompt: string, ids: string[]) => {
      switchToOwnerPageIfAllPages(ids);
      onSendFindingToAi?.(prompt, ids);
    },
    [switchToOwnerPageIfAllPages, onSendFindingToAi]
  );
  const [bundle, setBundle] = useState<ArchitectureReviewBundle | null>(cachedReview?.bundle ?? null);
  const [hclReport, setHclReport] = useState<HclValidationReport | null>(cachedReview?.hclReport ?? null);
  const [liveResult, setLiveResult] = useState<LiveGovernanceReviewBundle | null>(cachedReview?.liveResult ?? null);
  const [budget, setBudget] = useState("");
  const [debouncedBudget, setDebouncedBudget] = useState("");
  const [strict, setStrict] = useState(false);
  const [viewTab, setViewTab] = useState<FindingsViewTab>("actionable");
  const [sevFilter, setSevFilter] = useState("all");
  const [pillarFilter, setPillarFilter] = useState("all");
  const [statusFilter, setStatusFilter] = useState("all");
  const [autofixOnly, setAutofixOnly] = useState(false);
  const [autofixBusyId, setAutofixBusyId] = useState<string | null>(null);
  const [autofixDeltas, setAutofixDeltas] = useState<Record<string, number>>({});
  const [waiversSnap, setWaiversSnap] = useState<WorkspaceWaiversResponse | null>(null);
  const [waiverDraft, setWaiverDraft] = useState<WaiverDraft | null>(null);
  const { busy: loading, error, setError, run: runTask } = useWorkbenchTask();
  const reviewReqIdRef = useRef(0);

  useEffect(() => {
    const t = setTimeout(() => setDebouncedBudget(budget), BUDGET_DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [budget]);

  const loadWaivers = useCallback(() => {
    void api.listWorkspaceWaivers().then(setWaiversSnap).catch(() => undefined);
  }, [api]);

  const executeReview = useCallback(
    (budgetStr: string, force = false) => {
      if (!docId) return Promise.resolve();
      loadWaivers();
      const cacheKey = `${docId}:${docRevision}:${budgetStr}:${strict}${effectivePageId ? `:${effectivePageId}` : ""}`;
      if (!force && cachedReview && cachedReview.key === cacheKey) {
        setBundle(cachedReview.bundle);
        setHclReport(cachedReview.hclReport);
        setLiveResult(cachedReview.liveResult ?? null);
        return Promise.resolve();
      }
      const reqId = ++reviewReqIdRef.current;
      return runTask(async () => {
        setLiveResult(null);
        const parsedBudget = budgetStr.trim() ? Number(budgetStr) : undefined;
        const [revRes, valRes] = await Promise.all([
          effectivePageId
            ? api.getReview(docId, { budget: parsedBudget, strict, pageId: effectivePageId })
            : api.getReview(docId, { budget: parsedBudget, strict }),
          effectivePageId ? api.validateIac(docId, undefined, effectivePageId) : api.validateIac(docId)
        ]);
        if (reqId !== reviewReqIdRef.current) return;
        setBundle(revRes.bundle);
        setHclReport(valRes.report);
        onCacheReview?.({ key: cacheKey, bundle: revRes.bundle, hclReport: valRes.report });
      });
    },
    [api, docId, docRevision, strict, effectivePageId, cachedReview, onCacheReview, runTask, loadWaivers]
  );

  useEffect(() => {
    setAutofixDeltas({});
    void executeReview(debouncedBudget);
  }, [executeReview, debouncedBudget]);

  const findings = bundle?.review.findings ?? [];
  const { actionable: actionableFindings, checklist: checklistFindings, resolved: resolvedFindings, pillars } = useMemo(
    () => partitionFindings(findings),
    [findings]
  );

  const effectiveTab = resolveEffectiveFindingsTab(viewTab, statusFilter, sevFilter);

  const handleSelectTab = (tab: FindingsViewTab) => {
    setViewTab(tab);
    const next = reconcileFiltersForTab(tab, statusFilter, sevFilter);
    if (next.statusFilter !== statusFilter) setStatusFilter(next.statusFilter);
    if (next.sevFilter !== sevFilter) setSevFilter(next.sevFilter);
  };

  const handleStatusFilterChange = (val: string) => {
    setStatusFilter(val);
    if (val === "unknown") setViewTab("checklist");
    else if (val === "resolved") setViewTab("resolved");
    else if (val === "open" || val === "waived") setViewTab("actionable");
  };

  const activeBucket = effectiveTab === "checklist" ? checklistFindings : effectiveTab === "resolved" ? resolvedFindings : actionableFindings;
  const cacheKey = `${docId}:${docRevision}:${debouncedBudget}:${strict}${effectivePageId ? `:${effectivePageId}` : ""}`;
  const filteredFindings = useMemo(
    () =>
      filterFindingsBucket(activeBucket, {
        severity: sevFilter,
        pillar: pillarFilter,
        status: statusFilter,
        autofixOnly
      }),
    [activeBucket, sevFilter, pillarFilter, statusFilter, autofixOnly]
  );

  const handlePreviewAutofix = async (findingId: string) => {
    if (!docId) return;
    setAutofixBusyId(findingId);
    setError(null);
    try {
      const parsed = budget.trim() ? Number(budget) : undefined;
      const baseOpts =
        parsed !== undefined && Number.isFinite(parsed) && parsed > 0
          ? { monthly_budget_usd: parsed }
          : undefined;
      const opts =
        baseOpts || effectivePageId
          ? { ...(baseOpts ?? {}), ...(effectivePageId ? { page_id: effectivePageId } : {}) }
          : undefined;
      const preview = opts
        ? await api.previewFindingAutofix(docId, findingId, opts)
        : await api.previewFindingAutofix(docId, findingId);
      const delta = preview.guardrail_preview?.cost_delta?.delta_monthly_usd ?? 0;
      setAutofixDeltas((prev) => ({ ...prev, [findingId]: delta }));
      onPreviewAutofix?.(preview);
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setAutofixBusyId(null);
    }
  };

  if (!docId) {
    return <EmptyWorkbenchNotice title="AWS Well-Architected & Guardrails" />;
  }

  return (
    <div className="flex h-full flex-col p2a-bg-s p2a-txt">
      <div className="p2a-topbar">
        <div>
          <h2 className="text-sm font-bold">AWS Well-Architected &amp; Security/Cost Guardrails</h2>
          {bundle ? <p className="p2a-sm p2a-muted">{bundle.review.ruleset_version} &bull; {bundle.review.ruleset_hash.slice(0, 22)}... &bull; Est. ${bundle.pricing.total_monthly_usd_est.toFixed(2)}/mo &bull; {bundle.pricing.price_source}</p> : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {isMultiPage ? (
            <PageScopeSelect
              ariaLabel="Findings Page Scope"
              testId="findings-page-select"
              pages={pages}
              value={selectedPageId}
              onChange={handlePageScopeChange}
            />
          ) : null}
          <label className="flex items-center gap-1 text-xs p2a-sub"><span>Budget ($/mo):</span><PositiveNumericTextInput ariaLabel="Budget ($/mo)" testId="findings-budget-input" allowDecimal placeholder="e.g. 500" value={budget} onChange={setBudget} className="p2a-ctl w-24" /></label>
          <label className="flex items-center gap-1 text-xs p2a-sub"><input type="checkbox" checked={strict} onChange={(e) => setStrict(e.target.checked)} />Strict Gate</label>
          <button type="button" disabled={loading} onClick={() => void executeReview(budget, true)} className="p2a-btn-navy h-7 font-medium disabled:opacity-40"><IcoRefresh className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />Re-evaluate</button>
          {bundle ? (
            <>
              <button type="button" onClick={() => downloadTextFile(`${docId}.well-architected.md`, bundle.markdown_report, "text/markdown;charset=utf-8")} className={DL_CLS}><IcoDownload className="h-3.5 w-3.5" />Markdown</button>
              <JsonDownloadBtn filename={`${docId}.well-architected.json`} data={bundle} className={DL_CLS} />
            </>
          ) : null}
        </div>
      </div>

      {error ? <WorkbenchError message={error} onDismiss={() => setError(null)} /> : null}

      <div className="p2a-s3 flex-1 overflow-y-auto p-4">
        <AwsLiveGovernancePanel
          api={api}
          docId={docId}
          pageId={effectivePageId}
          budget={budget}
          strict={strict}
          cachedLiveResult={liveResult}
          getDiscoveryTargets={api.getDiscoveryTargets}
          onReconciledReview={(nextBundle, nextLive) => {
            setBundle(nextBundle);
            setLiveResult(nextLive);
            onCacheReview?.({ key: cacheKey, bundle: nextBundle, hclReport, liveResult: nextLive });
          }}
        />
        {bundle ? (
          <>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
              <StatCard label="Guardrail Gate">
                <div className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${bundle.review.guardrail_passed ? "p2a-tok" : "p2a-terr"}`}>
                  {bundle.review.guardrail_passed ? <IcoShield className="h-4 w-4" /> : <IcoAlert className="h-4 w-4" />}
                  {bundle.review.guardrail_passed ? "PASS" : "BLOCKED"}
                </div>
              </StatCard>
              {([
                ["Open", bundle.review.summary.open_count, "p2a-twarn"],
                ["Needs Config", bundle.review.summary.unknown_count, "p2a-sub"],
                ["Blocking", bundle.review.summary.blocking_guardrails, "p2a-terr"]
              ] as const).map(([l, v, cls]) => (
                <StatCard key={l} label={l}><div className={`mt-1 text-lg font-bold ${cls}`}>{v}</div></StatCard>
              ))}
              <StatCard label="Offline HCL Check">
                <div className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${hclReport?.valid ? "p2a-tok" : "p2a-terr"}`}>
                  <IcoCheck className="h-4 w-4" />
                  {hclReport ? `${hclReport.valid ? "PASS" : "FAIL"} (${hclReport.resource_addresses.length} res)` : "..."}
                </div>
              </StatCard>
            </div>

            <BudgetEstimateBanner evaluation={bundle.budget_evaluation} />

            <WaiverManagerPanel
              api={api}
              docId={docId}
              docRevision={docRevision}
              snapshot={waiversSnap}
              draft={waiverDraft}
              onSetDraft={setWaiverDraft}
              onMutated={(next) => {
                setWaiversSnap(next);
                void executeReview(budget, true);
              }}
              onError={setError}
            />

            {(() => {
              const diags = hclReport?.diagnostics ?? [];
              return hclReport && (!hclReport.valid || diags.length > 0) ? (
                <div data-testid="hcl-diagnostics-list" className="p2a-badge-danger rounded border p-3 text-xs">
                  <div className="font-semibold">Offline HCL Diagnostics ({diags.length})</div>
                  {diags.map((d, i) => (
                    <div key={`${d.code}-${i}`} className="mt-1 font-mono p2a-xs">
                      [{d.severity}] {d.file}:{d.line} {d.code}: {d.message}
                    </div>
                  ))}
                </div>
              ) : null;
            })()}

            <div data-testid="findings-filter-bar" className="flex flex-wrap items-center gap-1.5 text-xs">
              <OptSel
                ariaLabel="Filter Severity"
                testId="findings-filter-severity"
                value={sevFilter}
                onChange={setSevFilter}
                options={[
                  ["all", "Severity"],
                  ["critical", "Critical"],
                  ["high", "High"],
                  ["medium", "Medium"],
                  ["low", "Low"]
                ]}
              />
              <OptSel ariaLabel="Filter Pillar" testId="findings-filter-pillar" value={pillarFilter} onChange={setPillarFilter} options={[["all", "Pillars"], ...pillars.map((p) => [p, p.replace(/_/g, " ")] as const)]} />
              <OptSel ariaLabel="Filter Status" testId="findings-filter-status" value={statusFilter} onChange={handleStatusFilterChange} options={[["all", "Status"], "open", "unknown", "waived", "resolved"]} />
              <label className="flex items-center gap-1 px-1.5 p2a-xs p2a-sub">
                <input type="checkbox" data-testid="findings-filter-autofix" checked={autofixOnly} onChange={(e) => setAutofixOnly(e.target.checked)} />
                Autofix ({activeBucket.filter((f) => f.autofix_available).length})
              </label>
            </div>

            <div role="tablist" aria-label="Findings categories" className="flex flex-wrap items-center gap-1.5 border-b p2a-bdr pb-2">
              <button
                type="button"
                role="tab"
                aria-selected={effectiveTab === "actionable"}
                data-testid="findings-tab-actionable"
                onClick={() => handleSelectTab("actionable")}
                className={effectiveTab === "actionable" ? "p2a-btn-navy" : "p2a-btn-card"}
              >
                Actionable Findings ({actionableFindings.length})
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={effectiveTab === "checklist"}
                data-testid="findings-tab-checklist"
                onClick={() => handleSelectTab("checklist")}
                className={effectiveTab === "checklist" ? "p2a-btn-navy" : "p2a-btn-card"}
              >
                Verification Checklist — Needs Config ({checklistFindings.length})
              </button>
              {resolvedFindings.length > 0 || effectiveTab === "resolved" ? (
                <button
                  type="button"
                  role="tab"
                  aria-selected={effectiveTab === "resolved"}
                  data-testid="findings-tab-resolved"
                  onClick={() => handleSelectTab("resolved")}
                  className={effectiveTab === "resolved" ? "p2a-btn-navy" : "p2a-btn-card"}
                >
                  Verified / Resolved ({resolvedFindings.length})
                </button>
              ) : null}
            </div>

            <div className="p2a-s2">
              {effectiveTab === "actionable" && actionableFindings.length === 0 ? (
                <div data-testid="findings-actionable-empty" className="p2a-badge-success flex flex-wrap items-center justify-between gap-2 rounded border p-3 text-xs">
                  <div className="flex items-center gap-2">
                    <IcoShield className="h-4 w-4 shrink-0" />
                    <div>
                      <div className="font-bold">No confirmed violations</div>
                      <p className="p2a-sm opacity-90">All evaluated architecture rules have zero open violations.</p>
                    </div>
                  </div>
                  {checklistFindings.length > 0 ? (
                    <button
                      type="button"
                      data-testid="switch-to-checklist-btn"
                      onClick={() => handleSelectTab("checklist")}
                      className="p2a-btn-navy p2a-sm"
                    >
                      Verification Checklist ({checklistFindings.length})
                    </button>
                  ) : null}
                </div>
              ) : effectiveTab === "checklist" && checklistFindings.length === 0 ? (
                <div data-testid="findings-checklist-empty" className="p2a-badge-success flex flex-wrap items-center justify-between gap-2 rounded border p-3 text-xs">
                  <div className="flex items-center gap-2">
                    <IcoCheck className="h-4 w-4 shrink-0" />
                    <span className="font-semibold">All design-time configuration checks are verified.</span>
                  </div>
                  {isMultiPage && effectivePageId ? (
                    <button
                      type="button"
                      data-testid="findings-scope-all-pages-btn"
                      onClick={() => handlePageScopeChange("")}
                      className="p2a-btn-navy p2a-sm"
                    >
                      View All Pages ({pages.length})
                    </button>
                  ) : null}
                </div>
              ) : filteredFindings.length === 0 ? (
                <div className="p2a-card rounded border p-3 text-xs p2a-muted">
                  No findings match the active filters.
                </div>
              ) : (
                filteredFindings.map((f, idx) => (
                  <FindingCard
                    key={f.finding_id}
                    finding={f}
                    idx={idx}
                    autofixBusy={autofixBusyId === f.finding_id}
                    autofixDelta={autofixDeltas[f.finding_id]}
                    waiversSnap={waiversSnap}
                    onPreviewAutofix={(id) => void handlePreviewAutofix(id)}
                    onHighlightAffected={handleHighlightAffected}
                    onJumpToCanvas={onJumpToCanvas}
                    onSetWaiverDraft={setWaiverDraft}
                    onSendFindingToAi={onSendFindingToAi ? handleSendFindingToAi : undefined}
                  />
                ))
              )}
            </div>
          </>
        ) : null}
      </div>
    </div>
  );
};

export default FindingsWorkbenchView;
