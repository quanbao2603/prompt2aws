import React, { useCallback, useEffect, useState } from "react";
import { CheckCircle2, Download, RefreshCw, ShieldAlert, ShieldCheck, Sparkles } from "lucide-react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { GovernanceApiPort } from "../../api/client";
import type {
  ArchitectureFinding,
  ArchitectureReviewBundle,
  FindingAutoFixPreview,
  HclValidationReport
} from "../../api/types";
import { EmptyWorkbenchNotice, errMsg, WorkbenchError } from "../workbench/WorkbenchShared";

const StatCard: React.FC<{ label: string; children: React.ReactNode }> = ({ label, children }) => (
  <div className="p2a-card rounded border p-2.5">
    <div className="text-[10px] font-semibold uppercase text-[var(--p2a-text-muted)]">{label}</div>
    {children}
  </div>
);

const DL_CLS = "p2a-card inline-flex h-7 items-center gap-1 rounded border px-2 text-xs hover:bg-[var(--p2a-surface-hover)]";

export interface FindingsViewProps {
  api: GovernanceApiPort;
  docId: string;
  onHighlightAffected: (ids: string[]) => void;
  onJumpToCanvas: () => void;
  onPreviewAutofix?: (preview: FindingAutoFixPreview) => void;
  onSendFindingToAi?: (prompt: string, affectedIds: string[]) => void;
}

export function buildFindingAiPatchPrompt(finding: ArchitectureFinding): string {
  const affected = finding.affected_ids.length > 0 ? finding.affected_ids.join(", ") : "none";
  const steps = finding.remediation.map((r) => r.step.trim()).filter(Boolean).join("; ");
  return [
    `Fix Well-Architected finding [${finding.rule_id}] (${finding.severity.toUpperCase()} / ${finding.pillar}): ${finding.title}.`,
    `Affected IDs: ${affected}.`,
    finding.rationale ? `Issue: ${finding.rationale}` : "",
    steps ? `Remediation: ${steps}` : ""
  ]
    .filter(Boolean)
    .join("\n");
}

const BUDGET_DEBOUNCE_MS = 300;

function formatCostDelta(delta: number): string {
  if (!Number.isFinite(delta) || Math.abs(delta) < 0.005) return "$0.00/mo";
  const sign = delta > 0 ? "+" : "-";
  return `${sign}$${Math.abs(delta).toFixed(2)}/mo`;
}

export const FindingsWorkbenchView: React.FC<FindingsViewProps> = ({
  api,
  docId,
  onHighlightAffected,
  onJumpToCanvas,
  onPreviewAutofix,
  onSendFindingToAi
}) => {
  const [bundle, setBundle] = useState<ArchitectureReviewBundle | null>(null);
  const [hclReport, setHclReport] = useState<HclValidationReport | null>(null);
  const [budget, setBudget] = useState("");
  const [debouncedBudget, setDebouncedBudget] = useState("");
  const [strict, setStrict] = useState(false);
  const [loading, setLoading] = useState(false);
  const [autofixBusyId, setAutofixBusyId] = useState<string | null>(null);
  const [autofixDeltas, setAutofixDeltas] = useState<Record<string, number>>({});
  const [error, setError] = useState<string | null>(null);

  // Debounce budget input by 300ms to prevent API storm while typing (`P2-3`).
  useEffect(() => {
    const timer = setTimeout(() => setDebouncedBudget(budget), BUDGET_DEBOUNCE_MS);
    return () => clearTimeout(timer);
  }, [budget]);

  const executeReview = useCallback(
    async (budgetStr: string) => {
      if (!docId) return;
      setLoading(true);
      setError(null);
      try {
        const parsedBudget = budgetStr.trim() ? Number(budgetStr) : undefined;
        const [revRes, valRes] = await Promise.all([
          api.getReview(docId, { budget: parsedBudget, strict }),
          api.validateIac(docId)
        ]);
        setBundle(revRes.bundle);
        setHclReport(valRes.report);
      } catch (err) {
        setError(errMsg(err));
      } finally {
        setLoading(false);
      }
    },
    [api, docId, strict]
  );

  useEffect(() => {
    setAutofixDeltas({});
    void executeReview(debouncedBudget);
  }, [executeReview, debouncedBudget]);

  const handlePreviewAutofix = async (findingId: string) => {
    if (!docId) return;
    setAutofixBusyId(findingId);
    setError(null);
    try {
      const parsed = budget.trim() ? Number(budget) : undefined;
      const opts =
        parsed !== undefined && Number.isFinite(parsed) && parsed > 0
          ? { monthly_budget_usd: parsed }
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
    return <EmptyWorkbenchNotice title="AWS Well-Architected & Guardrails review" />;
  }

  return (
    <div className="flex h-full flex-col bg-[var(--p2a-surface-subtle)] text-[var(--p2a-text)]">
      <div className="p2a-panel flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5">
        <div>
          <h2 className="text-sm font-bold">
            AWS Well-Architected &amp; Security/Cost Guardrails
          </h2>
          {bundle ? (
            <p className="text-[11px] text-[var(--p2a-text-muted)]">
              {bundle.review.ruleset_version} &bull; {bundle.review.ruleset_hash.slice(0, 22)}...
              &bull; Est. ${bundle.pricing.total_monthly_usd_est.toFixed(2)}/mo
            </p>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-1 text-xs text-[var(--p2a-text-secondary)]">
            <span>Budget ($/mo):</span>
            <input
              type="number"
              min="0"
              placeholder="e.g. 500"
              aria-label="Budget ($/mo)"
              value={budget}
              onChange={(e) => setBudget(e.target.value)}
              className="p2a-input h-7 w-24 rounded border px-2 text-xs"
            />
          </label>
          <label className="flex items-center gap-1 text-xs text-[var(--p2a-text-secondary)]">
            <input
              type="checkbox"
              checked={strict}
              onChange={(e) => setStrict(e.target.checked)}
            />
            Strict Gate
          </label>
          <button
            type="button"
            disabled={loading}
            onClick={() => void executeReview(budget)}
            className="inline-flex h-7 items-center gap-1 rounded bg-[#232F3E] px-2.5 text-xs font-medium text-white hover:bg-slate-800 disabled:opacity-50"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            Re-evaluate
          </button>
          {bundle ? (
            <>
              <button
                type="button"
                onClick={() =>
                  downloadTextFile(
                    `${docId}.well-architected.md`,
                    bundle.markdown_report,
                    "text/markdown;charset=utf-8"
                  )
                }
                className={DL_CLS}
              >
                <Download className="h-3.5 w-3.5" />
                Markdown
              </button>
              <button
                type="button"
                onClick={() =>
                  downloadTextFile(
                    `${docId}.well-architected.json`,
                    JSON.stringify(bundle, null, 2),
                    "application/json"
                  )
                }
                className={DL_CLS}
              >
                <Download className="h-3.5 w-3.5" />
                JSON
              </button>
            </>
          ) : null}
        </div>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      <div className="flex-1 space-y-3 overflow-y-auto p-4">
        {bundle ? (
          <>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
              <StatCard label="Guardrail Gate">
                <div
                  className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${
                    bundle.review.guardrail_passed
                      ? "text-[var(--p2a-success-text)]"
                      : "text-[var(--p2a-danger-text)]"
                  }`}
                >
                  {bundle.review.guardrail_passed ? (
                    <ShieldCheck className="h-4 w-4" />
                  ) : (
                    <ShieldAlert className="h-4 w-4" />
                  )}
                  {bundle.review.guardrail_passed ? "PASS" : "BLOCKED"}
                </div>
              </StatCard>
              <StatCard label="Open">
                <div className="mt-1 text-lg font-bold text-[var(--p2a-accent-text)]">
                  {bundle.review.summary.open_count}
                </div>
              </StatCard>
              <StatCard label="Unknown (Missing Meta)">
                <div className="mt-1 text-lg font-bold text-[var(--p2a-text-secondary)]">
                  {bundle.review.summary.unknown_count}
                </div>
              </StatCard>
              <StatCard label="Blocking">
                <div className="mt-1 text-lg font-bold text-[var(--p2a-danger-text)]">
                  {bundle.review.summary.blocking_guardrails}
                </div>
              </StatCard>
              <StatCard label="Offline HCL Check">
                <div
                  className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${
                    hclReport?.valid
                      ? "text-[var(--p2a-success-text)]"
                      : "text-[var(--p2a-danger-text)]"
                  }`}
                >
                  <CheckCircle2 className="h-4 w-4" />
                  {hclReport
                    ? `${hclReport.valid ? "PASS" : "FAIL"} (${hclReport.resource_addresses.length} res)`
                    : "..."}
                </div>
              </StatCard>
            </div>

            <div className="space-y-2">
              {bundle.review.findings.map((f, idx) => (
                <div key={f.finding_id} className="p2a-card rounded border p-3 shadow-2xs">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--p2a-text-secondary)]">
                          {f.rule_id}
                        </span>
                        <span className="rounded bg-[var(--p2a-info-bg)] px-1.5 py-0.5 text-[10px] font-semibold uppercase text-[var(--p2a-info-text)]">
                          {f.pillar.replace(/_/g, " ")}
                        </span>
                        <span
                          className={`rounded border px-1.5 py-0.5 text-[10px] font-semibold uppercase ${
                            f.severity === "critical" || f.severity === "high"
                              ? "p2a-badge-danger"
                              : f.severity === "unknown"
                                ? "border-[var(--p2a-border)] bg-[var(--p2a-surface-chip)] text-[var(--p2a-text-secondary)]"
                                : "p2a-btn-accent"
                          }`}
                        >
                          {f.severity}
                        </span>
                        <span className="rounded border border-[var(--p2a-border)] px-1.5 py-0.5 text-[10px] uppercase text-[var(--p2a-text-muted)]">
                          {f.status}
                        </span>
                      </div>
                      <h3 className="text-xs font-bold">{f.title}</h3>
                      <p className="text-xs text-[var(--p2a-text-secondary)]">{f.rationale}</p>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      {autofixDeltas[f.finding_id] !== undefined ? (
                        <span
                          data-testid={`autofix-cost-delta-${f.finding_id}`}
                          className="rounded border border-[var(--p2a-border)] bg-[var(--p2a-surface-chip)] px-2 py-0.5 font-mono text-[11px] font-semibold text-[var(--p2a-text)]"
                        >
                          Cost Delta: {formatCostDelta(autofixDeltas[f.finding_id])}
                        </span>
                      ) : null}
                      {f.autofix_available ? (
                        <button
                          type="button"
                          disabled={autofixBusyId === f.finding_id}
                          data-testid={`preview-fix-${f.finding_id}`}
                          onClick={() => void handlePreviewAutofix(f.finding_id)}
                          className="inline-flex items-center gap-1 rounded bg-emerald-600 px-2 py-1 text-[11px] font-semibold text-white hover:bg-emerald-700 disabled:opacity-50"
                        >
                          {autofixBusyId === f.finding_id ? "Previewing..." : "Preview Fix"}
                        </button>
                      ) : null}
                      {f.affected_ids.length > 0 ? (
                        <button
                          type="button"
                          onClick={() => {
                            onHighlightAffected(f.affected_ids);
                            onJumpToCanvas();
                          }}
                          className="p2a-btn-accent shrink-0 rounded border px-2 py-1 text-[11px] font-medium hover:opacity-85"
                        >
                          Highlight ({f.affected_ids.length})
                        </button>
                      ) : null}
                      <button
                        type="button"
                        data-testid={`finding-send-ai-btn-${idx}`}
                        onClick={() => onSendFindingToAi?.(buildFindingAiPatchPrompt(f), f.affected_ids)}
                        className="p2a-card inline-flex items-center gap-1 rounded border px-2 py-1 text-[11px] font-medium hover:border-[#FF9900]"
                      >
                        <Sparkles className="h-3 w-3 text-[#FF9900]" />
                        Send to AI Patch
                      </button>
                    </div>
                  </div>
                  {f.remediation.length > 0 ? (
                    <div className="mt-2 rounded bg-[var(--p2a-surface-subtle)] px-2.5 py-1.5 text-[11px] text-[var(--p2a-text-secondary)]">
                      <span className="font-semibold">Remediation: </span>
                      {f.remediation.map((r) => r.step).join(" | ")}
                    </div>
                  ) : null}
                </div>
              ))}
            </div>
          </>
        ) : null}
      </div>
    </div>
  );
};

export default FindingsWorkbenchView;
