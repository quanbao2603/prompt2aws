import React, { useCallback, useEffect, useState } from "react";

import type { BudgetEstimateEvaluation } from "../../api/types";
import { downloadTextFile } from "../../api/artifactDownload";
import { DismissibleBanner } from "../shell/DismissibleBanner";
import { IcoDownload } from "../SvgIcon";

export const errMsg = (err: unknown): string => (err instanceof Error ? err.message : String(err));

export function useWorkbenchTask() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const run = useCallback(async (fn: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await fn();
    } catch (err) {
      setError(errMsg(err));
    } finally {
      setBusy(false);
    }
  }, []);

  return { busy, error, setError, notice, setNotice, run };
}

export const JsonDownloadBtn: React.FC<{ filename: string; data: unknown; label?: string; ariaLabel?: string; className?: string }> = ({
  filename, data, label = "JSON", ariaLabel, className = "p2a-btn-navy"
}) => (
  <button type="button" aria-label={ariaLabel} onClick={() => downloadTextFile(filename, JSON.stringify(data, null, 2), "application/json;charset=utf-8")} className={className}>
    <IcoDownload className="h-3.5 w-3.5" />{label}
  </button>
);

export const MetricCard: React.FC<{ label: string; value: string }> = ({ label, value }) => (
  <div className="p2a-card rounded-lg border p-3">
    <div className="p2a-sm font-medium p2a-muted">{label}</div>
    <div className="mt-1 font-mono text-lg font-bold p2a-txt">{value}</div>
  </div>
);

export const EmptyWorkbenchNotice: React.FC<{ title: string }> = ({ title }) => (
  <div className="flex h-full items-center justify-center p-8 text-center text-sm p2a-muted">Load a sample or import a document to inspect <strong>&nbsp;{title}</strong>.</div>
);

export function useDocumentPageScope(
  docId: string,
  activePageId: string | undefined,
  pages: ReadonlyArray<{ id: string }>,
  onReset?: () => void
) {
  const isMultiPage = pages.length > 1;
  const [selectedPageId, setSelectedPageId] = useState<string>(() =>
    isMultiPage && activePageId && pages.some((p) => p.id === activePageId) ? activePageId : ""
  );
  useEffect(() => {
    if (!isMultiPage) {
      setSelectedPageId("");
      return;
    }
    setSelectedPageId(activePageId && pages.some((p) => p.id === activePageId) ? activePageId : "");
    onReset?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [docId, activePageId, isMultiPage]);
  const selectPageScope = (next: string) => {
    setSelectedPageId(next);
    onReset?.();
  };
  return {
    isMultiPage,
    selectedPageId,
    effectivePageId: isMultiPage && selectedPageId ? selectedPageId : undefined,
    selectPageScope
  };
}

export const PageScopeSelect: React.FC<{
  ariaLabel: string;
  testId: string;
  pages: ReadonlyArray<{ id: string; name: string }>;
  value: string;
  onChange: (next: string) => void;
}> = ({ ariaLabel, testId, pages, value, onChange }) =>
  pages.length > 1 ? (
    <OptSel
      ariaLabel={ariaLabel}
      testId={testId}
      value={value}
      onChange={onChange}
      options={[["", `All Pages (${pages.length})`], ...pages.map((p) => [p.id, p.name || p.id] as const)]}
    />
  ) : null;

export const OptSel: React.FC<{
  ariaLabel: string; testId?: string; value: string; disabled?: boolean; className?: string;
  onChange: (val: string) => void; options: ReadonlyArray<string | readonly [string, string, boolean?]>;
}> = ({ ariaLabel, testId, value, disabled, className = "p2a-ctl", onChange, options }) => (
  <select aria-label={ariaLabel} data-testid={testId} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} className={className}>
    {options.map((o) => { const [v, l, dis] = typeof o === "string" ? [o, o, false] : o; return <option key={v} value={v} disabled={dis} className="p2a-option">{l}</option>; })}
  </select>
);

export const WorkbenchError: React.FC<{ message: string; onDismiss?: () => void }> = ({ message, onDismiss }) => (
  <DismissibleBanner tone="danger" className="m-4 p-3" onDismiss={onDismiss}><strong>Error:</strong> {message}</DismissibleBanner>
);

export const BudgetEstimateBanner: React.FC<{ evaluation?: BudgetEstimateEvaluation | null }> = ({
  evaluation
}) => {
  if (!evaluation || typeof evaluation.effective_monthly_budget_usd !== "number") return null;
  const verdict = evaluation.status ?? evaluation.budget_evaluation ?? "unavailable";
  const incomplete = evaluation.estimate_status !== "complete";
  const tone =
    verdict === "exceeded" ? "p2a-badge-danger" : incomplete ? "p2a-btn-accent" : "p2a-badge-success";
  return (
    <div data-testid="budget-estimate-banner" className={`${tone} rounded-lg border px-3 py-2 text-xs`}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span>
          <strong>Offline Estimate Threshold:</strong> ${evaluation.effective_monthly_budget_usd.toFixed(2)}/mo ·{" "}
          Status: <span className="font-mono uppercase">{verdict}</span> · Coverage:{" "}
          <span className="font-mono">{evaluation.estimate_status}</span>
        </span>
        <span className="font-mono p2a-xs">
          estimate_enforced={String(evaluation.monthly_budget_estimate_enforced)} · account_spend_enforced=
          {String(evaluation.monthly_budget_enforced)}
        </span>
      </div>
      <div className="mt-1 p2a-xs opacity-90">
        {incomplete ? "Incomplete estimate cannot pass under budget. " : ""}
        Advisory offline estimate threshold only — not an AWS billing or account spend limit.
      </div>
    </div>
  );
};
