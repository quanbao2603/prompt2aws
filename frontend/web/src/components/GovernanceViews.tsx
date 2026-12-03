import React, { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  GitCompareArrows,
  RefreshCw,
  ShieldAlert,
  ShieldCheck
} from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type {
  ArchitectureReviewBundle,
  HclValidationReport,
  SourceComparisonBundle
} from "../api/types";

function downloadTextBlob(filename: string, content: string, mimeType: string): void {
  const blob = new Blob([content], { type: mimeType });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
}

const SAMPLE_TF_SNIPPET = `resource "aws_s3_bucket" "app_data" {
  bucket = "prod-app-data"
}

resource "aws_db_instance" "primary" {
  engine         = "postgres"
  instance_class = "db.t4g.medium"
}
`;

const SAMPLE_CFN_SNIPPET = `AWSTemplateFormatVersion: '2010-09-09'
Resources:
  AppDataBucket:
    Type: AWS::S3::Bucket
    Properties:
      BucketName: prod-app-data
`;

export const FindingsWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  docId: string;
  onHighlightAffected: (ids: string[]) => void;
  onJumpToCanvas: () => void;
}> = ({ api, docId, onHighlightAffected, onJumpToCanvas }) => {
  const [bundle, setBundle] = useState<ArchitectureReviewBundle | null>(null);
  const [hclReport, setHclReport] = useState<HclValidationReport | null>(null);
  const [budget, setBudget] = useState<string>("");
  const [strict, setStrict] = useState(false);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const runReview = useCallback(async () => {
    if (!docId) return;
    setLoading(true);
    setError(null);
    try {
      const parsedBudget = budget.trim() ? Number(budget) : undefined;
      const [revRes, valRes] = await Promise.all([
        api.getReview(docId, { budget: parsedBudget, strict }),
        api.validateIac(docId)
      ]);
      setBundle(revRes.bundle);
      setHclReport(valRes.report);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [api, budget, docId, strict]);

  useEffect(() => {
    void runReview();
  }, [runReview]);

  if (!docId) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-slate-500">
        Load or create a diagram to run AWS Well-Architected &amp; Guardrails review.
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col bg-slate-50">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-200 bg-white px-4 py-2.5">
        <div>
          <h2 className="text-sm font-bold text-slate-900">
            AWS Well-Architected &amp; Security/Cost Guardrails
          </h2>
          {bundle ? (
            <p className="text-[11px] text-slate-500">
              {bundle.review.ruleset_version} &bull; {bundle.review.ruleset_hash.slice(0, 22)}...
              &bull; Est. ${bundle.pricing.total_monthly_usd_est.toFixed(2)}/mo
            </p>
          ) : null}
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-1 text-xs text-slate-600">
            <span>Budget ($/mo):</span>
            <input
              type="number"
              min="0"
              placeholder="e.g. 500"
              value={budget}
              onChange={(e) => setBudget(e.target.value)}
              className="h-7 w-24 rounded border border-slate-300 px-2 text-xs"
            />
          </label>
          <label className="flex items-center gap-1 text-xs text-slate-600">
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
            onClick={() => void runReview()}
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
                  downloadTextBlob(
                    `${docId}.well-architected.md`,
                    bundle.markdown_report,
                    "text/markdown;charset=utf-8"
                  )
                }
                className="inline-flex h-7 items-center gap-1 rounded border border-slate-300 bg-white px-2 text-xs text-slate-700 hover:bg-slate-100"
              >
                <Download className="h-3.5 w-3.5" />
                Markdown
              </button>
              <button
                type="button"
                onClick={() =>
                  downloadTextBlob(
                    `${docId}.well-architected.json`,
                    JSON.stringify(bundle, null, 2),
                    "application/json"
                  )
                }
                className="inline-flex h-7 items-center gap-1 rounded border border-slate-300 bg-white px-2 text-xs text-slate-700 hover:bg-slate-100"
              >
                <Download className="h-3.5 w-3.5" />
                JSON
              </button>
            </>
          ) : null}
        </div>
      </div>

      {error ? (
        <div className="m-4 rounded border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700">
          {error}
        </div>
      ) : null}

      <div className="flex-1 space-y-3 overflow-y-auto p-4">
        {bundle ? (
          <>
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
              <div className="rounded border border-slate-200 bg-white p-2.5">
                <div className="text-[10px] font-semibold uppercase text-slate-500">Guardrail Gate</div>
                <div
                  className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${
                    bundle.review.guardrail_passed ? "text-emerald-700" : "text-red-700"
                  }`}
                >
                  {bundle.review.guardrail_passed ? (
                    <ShieldCheck className="h-4 w-4" />
                  ) : (
                    <ShieldAlert className="h-4 w-4" />
                  )}
                  {bundle.review.guardrail_passed ? "PASS" : "BLOCKED"}
                </div>
              </div>
              <div className="rounded border border-slate-200 bg-white p-2.5">
                <div className="text-[10px] font-semibold uppercase text-slate-500">Open</div>
                <div className="mt-1 text-lg font-bold text-amber-700">
                  {bundle.review.summary.open_count}
                </div>
              </div>
              <div className="rounded border border-slate-200 bg-white p-2.5">
                <div className="text-[10px] font-semibold uppercase text-slate-500">
                  Unknown (Missing Meta)
                </div>
                <div className="mt-1 text-lg font-bold text-slate-700">
                  {bundle.review.summary.unknown_count}
                </div>
              </div>
              <div className="rounded border border-slate-200 bg-white p-2.5">
                <div className="text-[10px] font-semibold uppercase text-slate-500">Blocking</div>
                <div className="mt-1 text-lg font-bold text-red-700">
                  {bundle.review.summary.blocking_guardrails}
                </div>
              </div>
              <div className="rounded border border-slate-200 bg-white p-2.5">
                <div className="text-[10px] font-semibold uppercase text-slate-500">
                  Offline HCL Check
                </div>
                <div
                  className={`mt-1 inline-flex items-center gap-1 text-sm font-bold ${
                    hclReport?.valid ? "text-emerald-700" : "text-red-700"
                  }`}
                >
                  <CheckCircle2 className="h-4 w-4" />
                  {hclReport
                    ? `${hclReport.valid ? "PASS" : "FAIL"} (${hclReport.resource_addresses.length} res)`
                    : "..."}
                </div>
              </div>
            </div>

            <div className="space-y-2">
              {bundle.review.findings.map((f) => (
                <div
                  key={f.finding_id}
                  className="rounded border border-slate-200 bg-white p-3 shadow-2xs"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <div className="space-y-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-slate-700">
                          {f.rule_id}
                        </span>
                        <span className="rounded bg-sky-50 px-1.5 py-0.5 text-[10px] font-semibold uppercase text-sky-800">
                          {f.pillar.replace(/_/g, " ")}
                        </span>
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10px] font-semibold uppercase ${
                            f.severity === "critical" || f.severity === "high"
                              ? "bg-red-100 text-red-800"
                              : f.severity === "unknown"
                                ? "bg-slate-200 text-slate-700"
                                : "bg-amber-100 text-amber-800"
                          }`}
                        >
                          {f.severity}
                        </span>
                        <span className="rounded border border-slate-200 px-1.5 py-0.5 text-[10px] uppercase text-slate-600">
                          {f.status}
                        </span>
                      </div>
                      <h3 className="text-xs font-bold text-slate-900">{f.title}</h3>
                      <p className="text-xs text-slate-600">{f.rationale}</p>
                    </div>
                    {f.affected_ids.length > 0 ? (
                      <button
                        type="button"
                        onClick={() => {
                          onHighlightAffected(f.affected_ids);
                          onJumpToCanvas();
                        }}
                        className="shrink-0 rounded border border-amber-300 bg-amber-50 px-2 py-1 text-[11px] font-medium text-amber-900 hover:bg-amber-100"
                      >
                        Highlight ({f.affected_ids.length})
                      </button>
                    ) : null}
                  </div>
                  {f.remediation.length > 0 ? (
                    <div className="mt-2 rounded bg-slate-50 px-2.5 py-1.5 text-[11px] text-slate-700">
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

export const DriftWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  docId: string;
}> = ({ api, docId }) => {
  const [sourceKind, setSourceKind] = useState<"terraform" | "tfjson" | "cloudformation">(
    "terraform"
  );
  const [policy, setPolicy] = useState("manual_approval_merge");
  const [content, setContent] = useState(SAMPLE_TF_SNIPPET);
  const [result, setResult] = useState<SourceComparisonBundle | null>(null);
  const [previewMode, setPreviewMode] = useState<"drift" | "iac_to_diagram" | "diagram_to_iac">(
    "drift"
  );
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleCompare = async () => {
    if (!docId || !content.trim()) return;
    setLoading(true);
    setError(null);
    try {
      const res = await api.compareDrift(docId, {
        source_kind: sourceKind,
        source_id: `web-${sourceKind}`,
        content,
        policy
      });
      setResult(res.comparison);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  };

  if (!docId) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-slate-500">
        Load or create a diagram to compare against Terraform, State JSON, or CloudFormation/CDK.
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col bg-slate-50">
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-slate-200 bg-white px-4 py-2.5">
        <div>
          <h2 className="text-sm font-bold text-slate-900">
            Drift Detection &amp; Controlled Bi-Directional Sync
          </h2>
          <p className="text-[11px] text-slate-500">
            Non-destructive comparison &bull; Stale resources are never auto-deleted &bull; All sync
            proposals require explicit approval
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <select
            aria-label="IaC Source Format"
            value={sourceKind}
            onChange={(e) => {
              const next = e.target.value as "terraform" | "tfjson" | "cloudformation";
              setSourceKind(next);
              if (next === "cloudformation") setContent(SAMPLE_CFN_SNIPPET);
              else if (next === "terraform") setContent(SAMPLE_TF_SNIPPET);
            }}
            className="h-7 rounded border border-slate-300 bg-white px-2 text-xs"
          >
            <option value="terraform">Terraform HCL (.tf)</option>
            <option value="tfjson">Terraform show -json</option>
            <option value="cloudformation">CloudFormation / CDK</option>
          </select>
          <select
            aria-label="Source of Truth Policy"
            value={policy}
            onChange={(e) => setPolicy(e.target.value)}
            className="h-7 rounded border border-slate-300 bg-white px-2 text-xs"
          >
            <option value="manual_approval_merge">Manual Approval Merge (Default)</option>
            <option value="diagram_first">Diagram First</option>
            <option value="terraform_first">Terraform First</option>
            <option value="cloud_account_first">Cloud Account First</option>
          </select>
          <button
            type="button"
            disabled={loading}
            onClick={() => void handleCompare()}
            className="inline-flex h-7 items-center gap-1 rounded bg-[#FF9900] px-3 text-xs font-semibold text-slate-950 hover:bg-amber-400 disabled:opacity-50"
          >
            <GitCompareArrows className="h-3.5 w-3.5" />
            {loading ? "Comparing..." : "Compare Sources"}
          </button>
        </div>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-hidden p-4 lg:grid-cols-2">
        <div className="flex min-h-0 flex-col rounded border border-slate-200 bg-white">
          <div className="border-b border-slate-200 px-3 py-1.5 text-xs font-semibold text-slate-700">
            External IaC Source Input ({sourceKind})
          </div>
          <textarea
            aria-label="External IaC Source Content"
            value={content}
            onChange={(e) => setContent(e.target.value)}
            className="min-h-[220px] flex-1 resize-none p-3 font-mono text-xs text-slate-800 focus:outline-none"
          />
        </div>

        <div className="flex min-h-0 flex-col overflow-hidden rounded border border-slate-200 bg-white">
          <div className="flex items-center justify-between border-b border-slate-200 px-3 py-1.5">
            <div className="flex gap-1">
              {(["drift", "iac_to_diagram", "diagram_to_iac"] as const).map((tab) => (
                <button
                  key={tab}
                  type="button"
                  onClick={() => setPreviewMode(tab)}
                  className={`rounded px-2 py-1 text-[11px] font-medium ${
                    previewMode === tab
                      ? "bg-[#232F3E] text-white"
                      : "text-slate-600 hover:bg-slate-100"
                  }`}
                >
                  {tab === "drift"
                    ? "Drift Report"
                    : tab === "iac_to_diagram"
                      ? "IaC -> Diagram Proposal"
                      : "Diagram -> IaC Proposal"}
                </button>
              ))}
            </div>
            {result ? (
              <span className="rounded bg-amber-100 px-2 py-0.5 text-[10px] font-semibold text-amber-900">
                requires_approval=true
              </span>
            ) : null}
          </div>

          {error ? (
            <div className="m-3 rounded border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700">
              {error}
            </div>
          ) : null}

          <div className="flex-1 overflow-y-auto p-3 text-xs">
            {!result ? (
              <p className="text-slate-500">
                Paste Terraform HCL, <code>terraform show -json</code>, or CloudFormation/CDK YAML
                and click <strong>Compare Sources</strong>.
              </p>
            ) : previewMode === "drift" ? (
              <div className="space-y-2">
                <div className="flex flex-wrap gap-2 text-[11px]">
                  <span className="rounded bg-emerald-50 px-2 py-0.5 font-semibold text-emerald-800">
                    In Sync: {result.drift.in_sync_count}
                  </span>
                  <span className="rounded bg-amber-50 px-2 py-0.5 font-semibold text-amber-800">
                    Drift Items: {result.drift.items.length}
                  </span>
                  <span className="rounded bg-slate-100 px-2 py-0.5 font-semibold text-slate-700">
                    Stale Candidates (Protected): {result.drift.stale_candidates.length}
                  </span>
                </div>
                {result.drift.items.map((item) => (
                  <div
                    key={`${item.identity_key}-${item.kind}`}
                    className="rounded border border-slate-200 p-2"
                  >
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-white">
                        {item.kind}
                      </span>
                      <span className="font-mono text-[11px] font-semibold text-slate-800">
                        {item.identity_key}
                      </span>
                      <span className="text-[10px] text-slate-500">({item.resource_type})</span>
                      {item.stale_candidate ? (
                        <span className="inline-flex items-center gap-0.5 rounded bg-amber-100 px-1.5 py-0.5 text-[10px] font-semibold text-amber-900">
                          <AlertTriangle className="h-3 w-3" />
                          stale_candidate
                        </span>
                      ) : null}
                    </div>
                    <p className="mt-1 text-[11px] text-slate-600">{item.recommended_action}</p>
                  </div>
                ))}
              </div>
            ) : previewMode === "iac_to_diagram" ? (
              <div className="space-y-2">
                <div className="rounded bg-slate-50 p-2 text-[11px] text-slate-700">
                  <strong>Proposal:</strong> {result.source_to_diagram_proposal.proposal_id} &bull;{" "}
                  Layout pins preserved:{" "}
                  <strong>{String(result.source_to_diagram_proposal.layout_pins_preserved)}</strong>{" "}
                  &bull; Stale preserved:{" "}
                  <strong>{result.source_to_diagram_proposal.stale_candidates_preserved.length}</strong>
                </div>
                <pre className="overflow-x-auto rounded bg-slate-900 p-3 font-mono text-[11px] text-slate-100">
                  {JSON.stringify(result.source_to_diagram_proposal.topology_patch, null, 2)}
                </pre>
              </div>
            ) : (
              <div className="space-y-2">
                <div className="rounded bg-slate-50 p-2 text-[11px] text-slate-700">
                  <strong>Proposal:</strong> {result.diagram_to_iac_proposal.proposal_id} &bull;{" "}
                  Operations: <strong>{result.diagram_to_iac_proposal.operations.length}</strong>{" "}
                  &bull; Presentation-only skipped:{" "}
                  <strong>{String(result.diagram_to_iac_proposal.presentation_only_skipped)}</strong>
                </div>
                <pre className="overflow-x-auto rounded bg-slate-900 p-3 font-mono text-[11px] text-emerald-200">
                  {result.diagram_to_iac_proposal.proposed_hcl_preview ||
                    "# No IaC HCL changes required."}
                </pre>
              </div>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};

