import React, { useState } from "react";
import { AlertTriangle, GitCompareArrows } from "lucide-react";

import type { GovernanceApiPort } from "../../api/client";
import type { SourceComparisonBundle } from "../../api/types";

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

export interface DriftViewProps {
  api: GovernanceApiPort;
  docId: string;
}

export const DriftWorkbenchView: React.FC<DriftViewProps> = ({ api, docId }) => {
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
      <div className="flex h-full items-center justify-center text-sm text-[var(--p2a-text-muted)]">
        Load or create a diagram to compare against Terraform, State JSON, or CloudFormation/CDK.
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col bg-[var(--p2a-surface-subtle)] text-[var(--p2a-text)]">
      <div className="p2a-panel flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5">
        <div>
          <h2 className="text-sm font-bold">
            Drift Detection &amp; Controlled Bi-Directional Sync
          </h2>
          <p className="text-[11px] text-[var(--p2a-text-muted)]">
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
            className="p2a-input h-7 rounded border px-2 text-xs"
          >
            <option value="terraform" className="p2a-option">
              Terraform HCL (.tf)
            </option>
            <option value="tfjson" className="p2a-option">
              Terraform show -json
            </option>
            <option value="cloudformation" className="p2a-option">
              CloudFormation / CDK
            </option>
          </select>
          <select
            aria-label="Source of Truth Policy"
            value={policy}
            onChange={(e) => setPolicy(e.target.value)}
            className="p2a-input h-7 rounded border px-2 text-xs"
          >
            <option value="manual_approval_merge" className="p2a-option">
              Manual Approval Merge (Default)
            </option>
            <option value="diagram_first" className="p2a-option">
              Diagram First
            </option>
            <option value="terraform_first" className="p2a-option">
              Terraform First
            </option>
            <option value="cloud_account_first" className="p2a-option">
              Cloud Account First
            </option>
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
        <div className="p2a-card flex min-h-0 flex-col rounded border">
          <div className="border-b border-[var(--p2a-border)] px-3 py-1.5 text-xs font-semibold text-[var(--p2a-text-secondary)]">
            External IaC Source Input ({sourceKind})
          </div>
          <textarea
            aria-label="External IaC Source Content"
            value={content}
            onChange={(e) => setContent(e.target.value)}
            className="min-h-[220px] flex-1 resize-none bg-transparent p-3 font-mono text-xs text-[var(--p2a-text)] focus:outline-none"
          />
        </div>

        <div className="p2a-card flex min-h-0 flex-col overflow-hidden rounded border">
          <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-3 py-1.5">
            <div className="flex gap-1">
              {(["drift", "iac_to_diagram", "diagram_to_iac"] as const).map((tab) => (
                <button
                  key={tab}
                  type="button"
                  onClick={() => setPreviewMode(tab)}
                  className={`rounded px-2 py-1 text-[11px] font-medium ${
                    previewMode === tab
                      ? "bg-[#232F3E] text-white"
                      : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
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
              <span className="p2a-btn-accent rounded border px-2 py-0.5 text-[10px] font-semibold">
                requires_approval=true
              </span>
            ) : null}
          </div>

          {error ? (
            <div className="p2a-badge-danger m-3 rounded border px-3 py-2 text-xs">{error}</div>
          ) : null}

          <div className="flex-1 overflow-y-auto p-3 text-xs">
            {!result ? (
              <p className="text-[var(--p2a-text-muted)]">
                Paste Terraform HCL, <code>terraform show -json</code>, or CloudFormation/CDK YAML
                and click <strong>Compare Sources</strong>.
              </p>
            ) : previewMode === "drift" ? (
              <div className="space-y-2">
                <div className="flex flex-wrap gap-2 text-[11px]">
                  <span className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">
                    In Sync: {result.drift.in_sync_count}
                  </span>
                  <span className="p2a-btn-accent rounded border px-2 py-0.5 font-semibold">
                    Drift Items: {result.drift.items.length}
                  </span>
                  <span className="rounded bg-[var(--p2a-surface-chip)] px-2 py-0.5 font-semibold text-[var(--p2a-text-secondary)]">
                    Stale Candidates (Protected): {result.drift.stale_candidates.length}
                  </span>
                </div>
                {result.drift.items.map((item) => (
                  <div
                    key={`${item.identity_key}-${item.kind}`}
                    className="rounded border border-[var(--p2a-border)] p-2"
                  >
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-white">
                        {item.kind}
                      </span>
                      <span className="font-mono text-[11px] font-semibold">
                        {item.identity_key}
                      </span>
                      <span className="text-[10px] text-[var(--p2a-text-muted)]">
                        ({item.resource_type})
                      </span>
                      {item.stale_candidate ? (
                        <span className="p2a-btn-accent inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 text-[10px] font-semibold">
                          <AlertTriangle className="h-3 w-3" />
                          stale_candidate
                        </span>
                      ) : null}
                    </div>
                    <p className="mt-1 text-[11px] text-[var(--p2a-text-secondary)]">
                      {item.recommended_action}
                    </p>
                  </div>
                ))}
              </div>
            ) : previewMode === "iac_to_diagram" ? (
              <div className="space-y-2">
                <div className="rounded bg-[var(--p2a-surface-subtle)] p-2 text-[11px] text-[var(--p2a-text-secondary)]">
                  <strong>Proposal:</strong> {result.source_to_diagram_proposal.proposal_id} &bull;{" "}
                  Layout pins preserved:{" "}
                  <strong>{String(result.source_to_diagram_proposal.layout_pins_preserved)}</strong>{" "}
                  &bull; Stale preserved:{" "}
                  <strong>
                    {result.source_to_diagram_proposal.stale_candidates_preserved.length}
                  </strong>
                </div>
                <pre className="overflow-x-auto rounded bg-[var(--p2a-code-bg)] p-3 font-mono text-[11px] text-slate-100">
                  {JSON.stringify(result.source_to_diagram_proposal.topology_patch, null, 2)}
                </pre>
              </div>
            ) : (
              <div className="space-y-2">
                <div className="rounded bg-[var(--p2a-surface-subtle)] p-2 text-[11px] text-[var(--p2a-text-secondary)]">
                  <strong>Proposal:</strong> {result.diagram_to_iac_proposal.proposal_id} &bull;{" "}
                  Operations: <strong>{result.diagram_to_iac_proposal.operations.length}</strong>{" "}
                  &bull; Presentation-only skipped:{" "}
                  <strong>
                    {String(result.diagram_to_iac_proposal.presentation_only_skipped)}
                  </strong>
                </div>
                <pre className="overflow-x-auto rounded bg-[var(--p2a-code-bg)] p-3 font-mono text-[11px] text-emerald-200">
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

export default DriftWorkbenchView;
