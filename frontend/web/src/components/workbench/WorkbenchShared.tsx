import React, { useCallback, useState } from "react";

import type { BudgetEstimateEvaluation } from "../../api/types";
import { downloadTextFile } from "../../api/artifactDownload";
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

export const OptSel: React.FC<{
  ariaLabel: string; testId?: string; value: string; disabled?: boolean; className?: string;
  onChange: (val: string) => void; options: ReadonlyArray<string | readonly [string, string, boolean?]>;
}> = ({ ariaLabel, testId, value, disabled, className = "p2a-ctl", onChange, options }) => (
  <select aria-label={ariaLabel} data-testid={testId} value={value} disabled={disabled} onChange={(e) => onChange(e.target.value)} className={className}>
    {options.map((o) => { const [v, l, dis] = typeof o === "string" ? [o, o, false] : o; return <option key={v} value={v} disabled={dis} className="p2a-option">{l}</option>; })}
  </select>
);

export const WorkbenchError: React.FC<{ message: string }> = ({ message }) => (
  <div className="p2a-badge-danger m-4 rounded-lg border p-3 text-xs"><strong>Error:</strong> {message}</div>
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
