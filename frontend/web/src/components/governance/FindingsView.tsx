import React, { useCallback, useEffect, useState } from "react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { GovernanceApiPort } from "../../api/client";
import type {
  ArchitectureFinding,
  ArchitectureReviewBundle,
  FindingAutoFixPreview,
  HclValidationReport
} from "../../api/types";
import { IcoAlert, IcoCheck, IcoDownload, IcoRefresh, IcoShield, IcoSparkles } from "../SvgIcon";
import { EmptyWorkbenchNotice, errMsg, JsonDownloadBtn, useWorkbenchTask, WorkbenchError } from "../workbench/WorkbenchShared";

const StatCard: React.FC<{ label: string; children: React.ReactNode }> = ({ label, children }) => (
  <div className="p2a-card rounded border p-2">
    <div className="p2a-xs font-semibold uppercase p2a-muted">{label}</div>
    {children}
  </div>
);

const DL_CLS = "p2a-btn-card h-7";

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
  const [autofixBusyId, setAutofixBusyId] = useState<string | null>(null);
  const [autofixDeltas, setAutofixDeltas] = useState<Record<string, number>>({});
  const { busy: loading, error, setError, run: runTask } = useWorkbenchTask();

  useEffect(() => {
    const t = setTimeout(() => setDebouncedBudget(budget), BUDGET_DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [budget]);

  const executeReview = useCallback(
    (budgetStr: string) => {
      if (!docId) return Promise.resolve();
      return runTask(async () => {
        const parsedBudget = budgetStr.trim() ? Number(budgetStr) : undefined;
        const [revRes, valRes] = await Promise.all([
          api.getReview(docId, { budget: parsedBudget, strict }),
          api.validateIac(docId)
        ]);
        setBundle(revRes.bundle);
        setHclReport(valRes.report);
      });
    },
    [api, docId, strict, runTask]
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
    <div className="flex h-full flex-col p2a-bg-s p2a-txt">
      <div className="p2a-topbar">
        <div>
          <h2 className="text-sm font-bold">
            AWS Well-Architected &amp; Security/Cost Guardrails
          </h2>
          {bundle ? (
            <p className="p2a-sm p2a-muted">
              {bundle.review.ruleset_version} &bull; {bundle.review.ruleset_hash.slice(0, 22)}...
              &bull; Est. ${bundle.pricing.total_monthly_usd_est.toFixed(2)}/mo
            </p>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-1 text-xs p2a-sub">
            <span>Budget ($/mo):</span>
            <input type="number" min="0" placeholder="e.g. 500" aria-label="Budget ($/mo)" value={budget} onChange={(e) => setBudget(e.target.value)} className="p2a-ctl w-24" />
          </label>
          <label className="flex items-center gap-1 text-xs p2a-sub">
            <input type="checkbox" checked={strict} onChange={(e) => setStrict(e.target.checked)} />
            Strict Gate
          </label>
          <button type="button" disabled={loading} onClick={() => void executeReview(budget)} className="p2a-btn-navy h-7 font-medium disabled:opacity-40">
            <IcoRefresh className={`h-3.5 w-3.5 ${loading ? "animate-spin" : ""}`} />
            Re-evaluate
          </button>
          {bundle ? (
            <>
              <button type="button" onClick={() => downloadTextFile(`${docId}.well-architected.md`, bundle.markdown_report, "text/markdown;charset=utf-8")} className={DL_CLS}>
                <IcoDownload className="h-3.5 w-3.5" />
                Markdown
              </button>
              <JsonDownloadBtn filename={`${docId}.well-architected.json`} data={bundle} className={DL_CLS} />
            </>
          ) : null}
        </div>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      <div className="p2a-s3 flex-1 overflow-y-auto p-4">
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
                ["Unknown (Missing Meta)", bundle.review.summary.unknown_count, "p2a-sub"],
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

            <div className="p2a-s2">
              {bundle.review.findings.map((f, idx) => (
                <div key={f.finding_id} className="p2a-card rounded border p-3">
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="p2a-s1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="p2a-chip font-mono">{f.rule_id}</span>
                        <span className="rounded p2a-inf px-1.5 py-0.5 p2a-xs font-semibold uppercase p2a-tinf">{f.pillar.replace(/_/g, " ")}</span>
                        <span className={`p2a-tag uppercase ${f.severity === "critical" || f.severity === "high" ? "p2a-badge-danger" : f.severity === "unknown" ? "p2a-bdr p2a-bg-ch p2a-sub" : "p2a-btn-accent"}`}>{f.severity}</span>
                        <span className="p2a-tag p2a-bdr p2a-muted uppercase">{f.status}</span>
                      </div>
                      <h3 className="text-xs font-bold">{f.title}</h3>
                      <p className="p2a-sub text-xs">{f.rationale}</p>
                    </div>
                    <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                      {autofixDeltas[f.finding_id] !== undefined ? (
                        <span data-testid={`autofix-cost-delta-${f.finding_id}`} className="p2a-chip border p2a-bdr px-2 font-mono p2a-sm p2a-txt">
                          Cost Delta: {formatCostDelta(autofixDeltas[f.finding_id])}
                        </span>
                      ) : null}
                      {f.autofix_available ? (
                        <button type="button" disabled={autofixBusyId === f.finding_id} data-testid={`preview-fix-${f.finding_id}`} onClick={() => void handlePreviewAutofix(f.finding_id)} className="p2a-btn-emerald p2a-sm">
                          {autofixBusyId === f.finding_id ? "Previewing..." : "Preview Fix"}
                        </button>
                      ) : null}
                      {f.affected_ids.length > 0 ? (
                        <button type="button" onClick={() => { onHighlightAffected(f.affected_ids); onJumpToCanvas(); }} className="p2a-btn-accent p2a-ib shrink-0 px-2 py-1 p2a-sm font-medium hover:opacity-85">
                          Highlight ({f.affected_ids.length})
                        </button>
                      ) : null}
                      <button type="button" data-testid={`finding-send-ai-btn-${idx}`} onClick={() => onSendFindingToAi?.(buildFindingAiPatchPrompt(f), f.affected_ids)} className="p2a-cbtn">
                        <IcoSparkles className="h-3 w-3 p2a-aws" /> Send to AI Patch
                      </button>
                    </div>
                  </div>
                  {f.remediation.length > 0 ? (
                    <div className="p2a-sub mt-2 rounded p2a-bg-s px-2 py-1.5 p2a-sm">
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
