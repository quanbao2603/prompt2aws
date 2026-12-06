import React, { useEffect, useRef, useState } from "react";
import { AlertTriangle, Check, GitCompareArrows, Upload } from "lucide-react";

import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureDocument, DriftCompareResponse, WorkspaceIacFileEntry } from "../../api/types";

const CLS_CTL = "p2a-input h-7 rounded border px-2 text-xs";
const MAX_IAC_FILE_BYTES = 512 * 1024;
const ALLOWED_EXTS = [".tf", ".tfvars", ".json", ".yaml", ".yml"] as const;
const SAMPLE_TF = `resource "aws_s3_bucket" "app_data" {\n  bucket = "prod-app-data"\n}`;
const SAMPLE_CFN = `AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  AppDataBucket:\n    Type: AWS::S3::Bucket`;

function inferKind(name: string): "terraform" | "tfjson" | "cloudformation" {
  const lower = name.toLowerCase();
  if (lower.endsWith(".json")) return "tfjson";
  if (lower.endsWith(".yaml") || lower.endsWith(".yml")) return "cloudformation";
  return "terraform";
}

const entryPath = (f: WorkspaceIacFileEntry) => f.rel_path ?? f.relative_path ?? "";

export interface DriftViewProps {
  api: GovernanceApiPort;
  docId: string;
  document?: ArchitectureDocument | null;
  topologyFingerprint?: string;
  onDocMutated?: () => Promise<void> | void;
}

export const DriftWorkbenchView: React.FC<DriftViewProps> = ({
  api, docId, document, topologyFingerprint, onDocMutated
}) => {
  const [sourceKind, setSourceKind] = useState<"terraform" | "tfjson" | "cloudformation">("terraform");
  const [policy, setPolicy] = useState("manual_approval_merge");
  const [content, setContent] = useState(SAMPLE_TF);
  const [workspaceFiles, setWorkspaceFiles] = useState<WorkspaceIacFileEntry[]>([]);
  const [selectedPath, setSelectedPath] = useState("");
  const [compareResp, setCompareResp] = useState<DriftCompareResponse | null>(null);
  const [previewMode, setPreviewMode] = useState<"drift" | "iac_to_diagram" | "diagram_to_iac">("drift");
  const [loading, setLoading] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    if (!docId || typeof api.listWorkspaceIacFiles !== "function") return undefined;
    let active = true;
    void api.listWorkspaceIacFiles().then(
      (files) => {
        if (!active) return;
        setWorkspaceFiles(files);
        const first = files[0] ? entryPath(files[0]) : "";
        if (first) setSelectedPath((p) => p || first);
      },
      () => active && setWorkspaceFiles([])
    );
    return () => { active = false; };
  }, [api, docId]);

  const runAction = async (fn: () => Promise<void>) => {
    setLoading(true);
    setError(null);
    setNotice(null);
    try { await fn(); } catch (err) { setError(err instanceof Error ? err.message : String(err)); } finally { setLoading(false); }
  };

  const handleCompare = () =>
    docId && content.trim()
      ? void runAction(async () => setCompareResp(await api.compareDrift(docId, { source_kind: sourceKind, source_id: `web-${sourceKind}`, content, policy })))
      : undefined;

  const handleCompareWorkspacePath = () =>
    docId && selectedPath && typeof api.compareDriftPath === "function"
      ? void runAction(async () => setCompareResp(await api.compareDriftPath!(docId, { rel_path: selectedPath, source_kind: inferKind(selectedPath), policy })))
      : undefined;

  const handleFileUpload = (file: File | null | undefined) => {
    setError(null);
    setNotice(null);
    if (!file) return;
    if (!ALLOWED_EXTS.some((ext) => file.name.toLowerCase().endsWith(ext))) {
      return setError("Unsupported IaC file. Allowed: .tf, .tfvars, .json, .yaml, .yml");
    }
    if (file.size > MAX_IAC_FILE_BYTES) return setError("IaC file exceeds 512 KiB limit.");
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setSourceKind(inferKind(file.name));
        setContent(reader.result);
        setNotice(`Loaded "${file.name}" (${file.size} bytes).`);
      }
    };
    reader.onerror = () => setError("Failed to read uploaded file.");
    reader.readAsText(file);
  };

  const handleApplySync = (direction: "iac_to_diagram" | "diagram_to_iac") => {
    if (!compareResp || !document || typeof api.applyDriftSync !== "function") return;
    const token = compareResp.approval_token;
    if (!token) return setError("Missing approval_token from drift comparison.");
    const proposalId =
      compareResp.proposal_id ??
      (direction === "iac_to_diagram"
        ? compareResp.comparison.source_to_diagram_proposal.proposal_id
        : compareResp.comparison.diagram_to_iac_proposal.proposal_id);
    const baseFp = compareResp.base_topology_fingerprint ?? topologyFingerprint ?? compareResp.comparison.drift.diagram_topology_fingerprint;
    void runAction(async () => {
      const applied = await api.applyDriftSync!(docId, {
        direction,
        proposal_id: proposalId,
        expected_document_revision: document.document_revision,
        base_topology_fingerprint: baseFp,
        approval_token: token,
        request_id: `web-sync-${Date.now()}`,
        ...(direction === "diagram_to_iac" && selectedPath ? { target_rel_path: selectedPath } : {})
      });
      const written = applied.written_path ?? applied.outcome?.written_files?.[0];
      setNotice(direction === "diagram_to_iac" ? `Applied Diagram -> IaC sync${written ? ` to ${written}` : ""}.` : "Applied IaC -> Diagram sync proposal.");
      if (direction === "iac_to_diagram") await onDocMutated?.();
    });
  };

  if (!docId) {
    return (
      <div className="flex h-full items-center justify-center text-sm text-[var(--p2a-text-muted)]">
        Load or create a diagram to compare against Terraform, State JSON, or CloudFormation/CDK.
      </div>
    );
  }

  const result = compareResp?.comparison ?? null;
  const canApply = Boolean(compareResp?.approval_token && document && typeof api.applyDriftSync === "function");

  return (
    <div className="flex h-full flex-col bg-[var(--p2a-surface-subtle)] text-[var(--p2a-text)]">
      <div className="p2a-panel flex flex-wrap items-center justify-between gap-2 border-b px-4 py-2.5">
        <div>
          <h2 className="text-sm font-bold">Drift Detection &amp; Controlled Bi-Directional Sync</h2>
          <p className="text-[11px] text-[var(--p2a-text-muted)]">Non-destructive compare · Stale resources protected · Sync requires approval</p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <input ref={fileInputRef} type="file" accept=".tf,.tfvars,.json,.yaml,.yml" data-testid="drift-file-upload" className="hidden" onChange={(e) => { handleFileUpload(e.target.files?.[0]); e.target.value = ""; }} />
          <button type="button" onClick={() => fileInputRef.current?.click()} className={`${CLS_CTL} inline-flex items-center gap-1 font-medium`}>
            <Upload className="h-3 w-3" /> Upload IaC
          </button>
          {workspaceFiles.length > 0 ? (
            <>
              <select aria-label="Workspace IaC File" data-testid="drift-workspace-select" value={selectedPath} onChange={(e) => setSelectedPath(e.target.value)} className={`${CLS_CTL} max-w-[180px]`}>
                {workspaceFiles.map((f) => {
                  const p = entryPath(f);
                  return <option key={p} value={p} className="p2a-option">{p}</option>;
                })}
              </select>
              <button type="button" data-testid="drift-compare-path-btn" disabled={loading || !selectedPath} onClick={handleCompareWorkspacePath} className={`${CLS_CTL} font-semibold disabled:opacity-50`}>
                Compare File
              </button>
            </>
          ) : null}
          <select aria-label="IaC Source Format" value={sourceKind} onChange={(e) => { const next = e.target.value as "terraform" | "tfjson" | "cloudformation"; setSourceKind(next); if (next === "cloudformation") setContent(SAMPLE_CFN); else if (next === "terraform") setContent(SAMPLE_TF); }} className={CLS_CTL}>
            <option value="terraform" className="p2a-option">Terraform HCL (.tf)</option>
            <option value="tfjson" className="p2a-option">Terraform show -json</option>
            <option value="cloudformation" className="p2a-option">CloudFormation / CDK</option>
          </select>
          <select aria-label="Source of Truth Policy" value={policy} onChange={(e) => setPolicy(e.target.value)} className={CLS_CTL}>
            <option value="manual_approval_merge" className="p2a-option">Manual Approval Merge</option>
            <option value="diagram_first" className="p2a-option">Diagram First</option>
            <option value="terraform_first" className="p2a-option">Terraform First</option>
            <option value="cloud_account_first" className="p2a-option">Cloud Account First</option>
          </select>
          <button type="button" disabled={loading} onClick={handleCompare} className="inline-flex h-7 items-center gap-1 rounded bg-[#FF9900] px-3 text-xs font-semibold text-slate-950 disabled:opacity-50">
            <GitCompareArrows className="h-3.5 w-3.5" /> {loading ? "Comparing..." : "Compare Sources"}
          </button>
        </div>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-hidden p-4 lg:grid-cols-2">
        <div className="p2a-card flex min-h-0 flex-col rounded border">
          <div className="border-b border-[var(--p2a-border)] px-3 py-1.5 text-xs font-semibold text-[var(--p2a-text-secondary)]">External IaC Source Input ({sourceKind})</div>
          <textarea aria-label="External IaC Source Content" value={content} onChange={(e) => setContent(e.target.value)} className="min-h-52 flex-1 resize-none bg-transparent p-3 font-mono text-xs text-[var(--p2a-text)] focus:outline-none" />
        </div>

        <div className="p2a-card flex min-h-0 flex-col overflow-hidden rounded border">
          <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-3 py-1.5">
            <div className="flex gap-1">
              {(["drift", "iac_to_diagram", "diagram_to_iac"] as const).map((tab) => (
                <button key={tab} type="button" onClick={() => setPreviewMode(tab)} className={`rounded px-2 py-1 text-[11px] font-medium ${previewMode === tab ? "bg-[#232F3E] text-white" : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"}`}>
                  {tab === "drift" ? "Drift Report" : tab === "iac_to_diagram" ? "IaC -> Diagram Proposal" : "Diagram -> IaC Proposal"}
                </button>
              ))}
            </div>
            {result ? <span className="p2a-btn-accent rounded border px-2 py-0.5 text-[10px] font-semibold">requires_approval=true</span> : null}
          </div>

          {error ? <div className="p2a-badge-danger m-3 rounded border px-3 py-2 text-xs">{error}</div> : null}
          {notice ? <div className="p2a-badge-success m-3 rounded border px-3 py-2 text-xs">{notice}</div> : null}

          <div className="flex-1 overflow-y-auto p-3 text-xs">
            {!result ? (
              <p className="text-[var(--p2a-text-muted)]">Upload or select a workspace IaC file, or paste content and click <strong>Compare Sources</strong>.</p>
            ) : previewMode === "drift" ? (
              <div className="space-y-2">
                <div className="flex flex-wrap gap-2 text-[11px]">
                  <span className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">In Sync: {result.drift.in_sync_count}</span>
                  <span className="p2a-btn-accent rounded border px-2 py-0.5 font-semibold">Drift Items: {result.drift.items.length}</span>
                  <span className="rounded bg-[var(--p2a-surface-chip)] px-2 py-0.5 font-semibold text-[var(--p2a-text-secondary)]">Stale Candidates (Protected): {result.drift.stale_candidates.length}</span>
                </div>
                {result.drift.items.map((item) => (
                  <div key={`${item.identity_key}-${item.kind}`} className="rounded border border-[var(--p2a-border)] p-2">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono text-[10px] text-white">{item.kind}</span>
                      <span className="font-mono text-[11px] font-semibold">{item.identity_key}</span>
                      <span className="text-[10px] text-[var(--p2a-text-muted)]">({item.resource_type})</span>
                      {item.stale_candidate ? (
                        <span className="p2a-btn-accent inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 text-[10px] font-semibold"><AlertTriangle className="h-3 w-3" /> stale_candidate</span>
                      ) : null}
                    </div>
                    <p className="mt-1 text-[11px] text-[var(--p2a-text-secondary)]">{item.recommended_action}</p>
                  </div>
                ))}
              </div>
            ) : (
              <div className="space-y-2">
                <div className="flex flex-wrap items-center justify-between gap-2 rounded bg-[var(--p2a-surface-subtle)] p-2 text-[11px] text-[var(--p2a-text-secondary)]">
                  <span>
                    {previewMode === "iac_to_diagram" ? (
                      <><strong>Proposal:</strong> {result.source_to_diagram_proposal.proposal_id} · Pins preserved: <strong>{String(result.source_to_diagram_proposal.layout_pins_preserved)}</strong> · Stale preserved: <strong>{result.source_to_diagram_proposal.stale_candidates_preserved.length}</strong></>
                    ) : (
                      <><strong>Proposal:</strong> {result.diagram_to_iac_proposal.proposal_id} · Operations: <strong>{result.diagram_to_iac_proposal.operations.length}</strong> · Skipped presentation: <strong>{String(result.diagram_to_iac_proposal.presentation_only_skipped)}</strong></>
                    )}
                  </span>
                  <button type="button" data-testid="drift-apply-sync-btn" disabled={loading || !canApply} onClick={() => handleApplySync(previewMode)} className="inline-flex items-center gap-1 rounded bg-emerald-600 px-2.5 py-1 text-[11px] font-semibold text-white disabled:opacity-40">
                    <Check className="h-3 w-3" /> Approve &amp; Apply Sync
                  </button>
                </div>
                <pre className="overflow-x-auto rounded bg-[var(--p2a-code-bg)] p-3 font-mono text-[11px] text-slate-100">
                  {previewMode === "iac_to_diagram" ? JSON.stringify(result.source_to_diagram_proposal.topology_patch, null, 2) : result.diagram_to_iac_proposal.proposed_hcl_preview || "# No IaC HCL changes required."}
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
