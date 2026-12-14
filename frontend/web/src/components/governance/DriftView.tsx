import React, { useEffect, useRef, useState } from "react";

import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureDocument, DriftCompareResponse, WorkspaceIacFileEntry } from "../../api/types";
import type { DriftCanvasPreviewRequest } from "../../hooks/usePreviewCoordinator";
import { IcoAlert, IcoCheck, IcoCompare, IcoDownload, IcoEye } from "../SvgIcon";
import { EmptyWorkbenchNotice, OptSel, useWorkbenchTask, WorkbenchError } from "../workbench/WorkbenchShared";

const CLS_CTL = "p2a-ctl";
const CLS_BADGE = "rounded border px-2 py-0.5 font-semibold";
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
  onPreviewOnCanvas?: (req: DriftCanvasPreviewRequest) => Promise<void> | void;
}

export const DriftWorkbenchView: React.FC<DriftViewProps> = ({
  api, docId, document, topologyFingerprint, onDocMutated, onPreviewOnCanvas
}) => {
  const [sourceKind, setSourceKind] = useState<"terraform" | "tfjson" | "cloudformation">("terraform");
  const [policy, setPolicy] = useState("manual_approval_merge");
  const [content, setContent] = useState(SAMPLE_TF);
  const [workspaceFiles, setWorkspaceFiles] = useState<WorkspaceIacFileEntry[]>([]);
  const [selectedPath, setSelectedPath] = useState("");
  const [compareResp, setCompareResp] = useState<DriftCompareResponse | null>(null);
  const [previewMode, setPreviewMode] = useState<"drift" | "iac_to_diagram" | "diagram_to_iac">("drift");
  const { busy: loading, error, setError, notice, setNotice, run: runAction } = useWorkbenchTask();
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
      return setError("Unsupported file (.tf, .tfvars, .json, .yaml, .yml).");
    }
    if (file.size > MAX_IAC_FILE_BYTES) return setError("File exceeds 512 KiB.");
    const reader = new FileReader();
    reader.onload = () => {
      if (typeof reader.result === "string") {
        setSourceKind(inferKind(file.name));
        setContent(reader.result);
        setNotice(`Loaded "${file.name}" (${file.size} B).`);
      }
    };
    reader.onerror = () => setError("Failed to read file.");
    reader.readAsText(file);
  };

  const handleApplySync = (direction: "iac_to_diagram" | "diagram_to_iac") => {
    if (!compareResp || !document || typeof api.applyDriftSync !== "function") return;
    const token = compareResp.approval_token;
    if (!token) return setError("Missing approval_token.");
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
      setNotice(direction === "diagram_to_iac" ? `Synced Diagram -> IaC${written ? ` (${written})` : ""}.` : "Synced IaC -> Diagram.");
      if (direction === "iac_to_diagram") await onDocMutated?.();
    });
  };

  if (!docId) {
    return <EmptyWorkbenchNotice title="Drift Detection & Controlled Bi-Directional Sync" />;
  }

  const handleSourceKindChange = (next: "terraform" | "tfjson" | "cloudformation") => {
    const trimmed = content.trim();
    const isDefaultOrEmpty = !trimmed || content === SAMPLE_TF || content === SAMPLE_CFN;
    if (!isDefaultOrEmpty) {
      const ok =
        typeof window !== "undefined" && typeof window.confirm === "function"
          ? window.confirm("Replace current IaC with default template?")
          : false;
      if (!ok) {
        setSourceKind(next);
        return;
      }
    }
    setSourceKind(next);
    if (next === "cloudformation") setContent(SAMPLE_CFN);
    else if (next === "terraform") setContent(SAMPLE_TF);
  };

  const result = compareResp?.comparison ?? null;
  const s2d = result?.source_to_diagram_proposal;
  const d2i = result?.diagram_to_iac_proposal;
  const canApply = Boolean(compareResp?.approval_token && document && api.applyDriftSync);
  const missingTargetForWrite = previewMode === "diagram_to_iac" && !selectedPath;

  return (
    <div className="flex h-full flex-col p2a-bg-s p2a-txt">
      <div className="p2a-topbar">
        <div>
          <h2 className="text-sm font-bold">Drift Detection &amp; Controlled Bi-Directional Sync</h2>
          <p className="p2a-sm p2a-muted">Non-destructive · Stale protected · Approval-gated</p>
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <input ref={fileInputRef} type="file" accept=".tf,.tfvars,.json,.yaml,.yml" data-testid="drift-file-upload" className="hidden" onChange={(e) => { handleFileUpload(e.target.files?.[0]); e.target.value = ""; }} />
          <button type="button" onClick={() => fileInputRef.current?.click()} className={`${CLS_CTL} inline-flex items-center gap-1 font-medium`}><IcoDownload className="h-3 w-3" style={{ transform: "rotate(180deg)" }} /> Upload IaC</button>
          {workspaceFiles.length > 0 ? (
            <>
              <OptSel ariaLabel="Workspace IaC File" testId="drift-workspace-select" value={selectedPath} onChange={setSelectedPath} className={`${CLS_CTL} max-w-44`} options={workspaceFiles.map((f) => { const p = entryPath(f); return [p, p] as const; })} />
              <button type="button" data-testid="drift-compare-path-btn" disabled={loading || !selectedPath} onClick={handleCompareWorkspacePath} className={`${CLS_CTL} font-semibold disabled:opacity-40`}>Compare File</button>
            </>
          ) : null}
          <OptSel ariaLabel="IaC Source Format" value={sourceKind} onChange={(v) => handleSourceKindChange(v as "terraform" | "tfjson" | "cloudformation")} options={[["terraform", "Terraform (.tf)"], ["tfjson", "TF JSON"], ["cloudformation", "CloudFormation"]]} />
          <OptSel ariaLabel="Source of Truth Policy" value={policy} onChange={setPolicy} options={[["manual_approval_merge", "Manual Approval"], ["diagram_first", "Diagram First"], ["terraform_first", "Terraform First"], ["cloud_account_first", "AWS First"]]} />
          <button type="button" disabled={loading} onClick={handleCompare} className="inline-flex h-7 items-center gap-1 rounded p2a-bg-aws px-3 text-xs font-semibold disabled:opacity-40">
            <IcoCompare className="h-3.5 w-3.5" /> {loading ? "Comparing..." : "Compare Sources"}
          </button>
        </div>
      </div>

      <div className="grid min-h-0 flex-1 grid-cols-1 gap-3 overflow-hidden p-4 lg:grid-cols-2">
        <div className="p2a-card flex min-h-0 flex-col rounded border">
          <div className="border-b p2a-bdr px-3 py-1.5 text-xs font-semibold p2a-sub">External IaC Source ({sourceKind})</div>
          <textarea aria-label="External IaC Source Content" value={content} onChange={(e) => setContent(e.target.value)} className="min-h-52 flex-1 resize-none bg-transparent p-3 font-mono text-xs focus:outline-none" />
        </div>

        <div className="p2a-card flex min-h-0 flex-col overflow-hidden rounded border">
          <div className="flex items-center justify-between border-b p2a-bdr px-3 py-1.5">
            <div className="flex gap-1">
              {(["drift", "iac_to_diagram", "diagram_to_iac"] as const).map((tab) => (
                <button key={tab} type="button" onClick={() => setPreviewMode(tab)} className={`rounded px-2 py-1 p2a-sm font-medium ${previewMode === tab ? "p2a-navy" : "p2a-sub"}`}>
                  {tab === "drift" ? "Drift Report" : tab === "iac_to_diagram" ? "IaC -> Diagram Proposal" : "Diagram -> IaC Proposal"}
                </button>
              ))}
            </div>
            {result ? <span className={`p2a-btn-accent ${CLS_BADGE} p2a-xs`}>requires_approval=true</span> : null}
          </div>

          {error ? <WorkbenchError message={error} /> : null}
          {notice ? <div className="p2a-badge-success m-3 rounded border px-3 py-2 text-xs">{notice}</div> : null}

          <div className="flex-1 overflow-y-auto p-3 text-xs">
            {!result ? <p className="p2a-muted">Load or paste IaC and click <strong>Compare Sources</strong>.</p> : previewMode === "drift" ? (
              <div className="p2a-s2">
                <div className="flex flex-wrap gap-2 p2a-sm">
                  <span className={`p2a-badge-success ${CLS_BADGE}`}>In Sync: {result.drift.in_sync_count}</span>
                  <span className={`p2a-btn-accent ${CLS_BADGE}`}>Drift Items: {result.drift.items.length}</span>
                  <span className="rounded p2a-bg-ch px-2 py-0.5 font-semibold p2a-sub">Stale Candidates (Protected): {result.drift.stale_candidates.length}</span>
                </div>
                {result.drift.items.map((item) => (
                  <div key={`${item.identity_key}-${item.kind}`} className="rounded border p2a-bdr p-2">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono p2a-xs text-white">{item.kind}</span>
                      <span className={`p2a-tag uppercase ${item.severity === "high" || item.severity === "critical" ? "p2a-badge-danger" : "p2a-btn-accent"}`}>{item.severity}</span>
                      <span className="font-mono p2a-sm font-semibold">{item.identity_key}</span>
                      <span className="p2a-xs p2a-muted">({item.resource_type})</span>
                      {item.stale_candidate ? <span className="p2a-btn-accent inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 p2a-xs font-semibold"><IcoAlert className="h-3 w-3" /> stale_candidate</span> : null}
                    </div>
                    {item.field_diffs.length ? (
                      <ul className="mt-1.5 flex flex-col gap-1 border-t p2a-bdr pt-1.5">
                        {item.field_diffs.map((d) => (
                          <li key={d.field} className="flex flex-wrap items-center gap-1.5 font-mono p2a-xs">
                            <span className="font-semibold p2a-txt">{d.field}:</span>
                            <span className="p2a-muted">{d.diagram_value ?? "unset"}</span>
                            <span className="p2a-muted">-&gt;</span>
                            <span className="p2a-tinf">{d.source_value ?? "unset"}</span>
                          </li>
                        ))}
                      </ul>
                    ) : null}
                    <p className="mt-1 p2a-sm p2a-sub">{item.recommended_action}</p>
                  </div>
                ))}
              </div>
            ) : (
              <div className="p2a-s2">
                <div className="flex flex-wrap items-center justify-between gap-2 rounded p2a-bg-s p-2 p2a-sm p2a-sub">
                  <span>
                    {previewMode === "iac_to_diagram" && s2d
                      ? <><strong>Proposal:</strong> {s2d.proposal_id} · Pins: <strong>{String(s2d.layout_pins_preserved)}</strong> · Stale: <strong>{s2d.stale_candidates_preserved.length}</strong></>
                      : d2i ? <><strong>Proposal:</strong> {d2i.proposal_id} · Ops: <strong>{d2i.operations.length}</strong> · Skipped: <strong>{String(d2i.presentation_only_skipped)}</strong></> : null}
                  </span>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {previewMode === "iac_to_diagram" && s2d && onPreviewOnCanvas ? (
                      <button
                        type="button"
                        data-testid="drift-preview-canvas-btn"
                        disabled={loading || !canApply}
                        onClick={() => void onPreviewOnCanvas({
                          docId,
                          revision: document?.document_revision ?? 0,
                          baseFp: compareResp?.base_topology_fingerprint ?? topologyFingerprint ?? compareResp?.comparison.drift.diagram_topology_fingerprint ?? "",
                          proposalId: compareResp?.proposal_id ?? s2d.proposal_id,
                          topologyPatch: s2d.topology_patch,
                          approvalToken: compareResp?.approval_token,
                          summary: s2d.topology_patch.summary
                        })}
                        className="p2a-btn-card p2a-sm"
                      >
                        <IcoEye className="h-3 w-3" /> Preview on Canvas
                      </button>
                    ) : null}
                    <button type="button" data-testid="drift-apply-sync-btn" disabled={loading || !canApply || missingTargetForWrite} title={missingTargetForWrite ? "Select a workspace IaC file first" : undefined} onClick={() => handleApplySync(previewMode)} className="p2a-btn-emerald p2a-sm">
                      <IcoCheck className="h-3 w-3" /> Approve &amp; Apply Sync
                    </button>
                  </div>
                </div>
                <pre className="overflow-x-auto rounded p2a-code p-3 font-mono p2a-sm text-slate-100">
                  {previewMode === "iac_to_diagram" ? JSON.stringify(s2d?.topology_patch, null, 2) : d2i?.proposed_hcl_preview || "# No IaC changes."}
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
