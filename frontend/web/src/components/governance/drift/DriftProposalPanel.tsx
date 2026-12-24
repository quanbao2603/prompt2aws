import React from "react";

import type { ArchitectureDocument, DriftCompareResponse } from "../../../api/types";
import { IdeCodeView } from "../../code/IdeCodeView";
import { IcoAlert, IcoCheck, IcoEye } from "../../SvgIcon";
import {
  isDiagramToIacSupported,
  resolvePreviewTargetPaths,
  summarizeTopologyOperation
} from "./driftHelpers";

const CLS_BADGE = "rounded border px-2 py-0.5 font-semibold";

export interface DriftProposalPanelProps {
  mode: "iac_to_diagram" | "diagram_to_iac";
  compareResp: DriftCompareResponse;
  document?: ArchitectureDocument | null;
  selectedPath: string;
  loading: boolean;
  applied: boolean;
  onPreviewCanvas?: () => void;
  onApplySync: (direction: "iac_to_diagram" | "diagram_to_iac") => void;
}

export const DriftProposalPanel: React.FC<DriftProposalPanelProps> = ({
  mode,
  compareResp,
  document,
  selectedPath,
  loading,
  applied,
  onPreviewCanvas,
  onApplySync
}) => {
  const result = compareResp.comparison;
  const s2d = result.source_to_diagram_proposal;
  const d2i = result.diagram_to_iac_proposal;
  const comparedKind = compareResp.source_kind ?? compareResp.source_rel_path ?? result.import_preview?.source_kind ?? "terraform";
  const isCloudSource = comparedKind === "aws_account" || comparedKind === "ministack";
  const d2iSupported = isDiagramToIacSupported(comparedKind) && !isCloudSource;

  const hasWorkspaceFile = Boolean(selectedPath);
  const missingTargetForWrite = mode === "diagram_to_iac" && d2iSupported && !hasWorkspaceFile;
  const canApply = Boolean(compareResp.approval_token && document && !applied);

  // Truthful list of target files about to be written:
  // - When comparing a workspace file (`source_rel_path`), backend computes exact target paths.
  // - When comparing pasted HCL, apply prefix/leaf from selectedPath (or `main.tf`).
  const rawTargetFiles = compareResp.diagram_to_iac_target_files ?? [];
  const targetFiles = compareResp.source_rel_path
    ? rawTargetFiles
    : resolvePreviewTargetPaths(rawTargetFiles, selectedPath || "main.tf");

  const ops = s2d.topology_patch.operations ?? [];
  const d2iOps = d2i.operations ?? [];

  return (
    <div className="p2a-s2">
      <div className="flex flex-wrap items-center justify-between gap-2 rounded p2a-bg-s p-2 p2a-sm p2a-sub">
        <span>
          {mode === "iac_to_diagram" ? (
            <>
              <strong>Proposal:</strong> {s2d.proposal_id} · Pins:{" "}
              <strong>{String(s2d.layout_pins_preserved)}</strong> · Stale:{" "}
              <strong>{s2d.stale_candidates_preserved.length}</strong>
            </>
          ) : (
            <>
              <strong>Proposal:</strong> {d2i.proposal_id} · Ops:{" "}
              <strong>{d2iOps.length}</strong> · Skipped:{" "}
              <strong>{String(d2i.presentation_only_skipped)}</strong>
            </>
          )}
        </span>
        <div className="flex shrink-0 items-center gap-1.5">
          {mode === "iac_to_diagram" && s2d && onPreviewCanvas ? (
            <button
              type="button"
              data-testid="drift-preview-canvas-btn"
              disabled={loading || !document}
              onClick={onPreviewCanvas}
              className="p2a-btn-card p2a-sm"
            >
              <IcoEye className="h-3 w-3" /> Preview on Canvas
            </button>
          ) : null}
          <button
            type="button"
            data-testid="drift-apply-sync-btn"
            disabled={loading || !canApply || missingTargetForWrite || (mode === "diagram_to_iac" && !d2iSupported)}
            title={
              applied
                ? "Proposal already applied"
                : missingTargetForWrite
                  ? "Select a workspace IaC file first"
                  : mode === "diagram_to_iac" && !d2iSupported
                    ? "Diagram -> IaC disk write supports Terraform HCL targets only"
                    : undefined
            }
            onClick={() => onApplySync(mode)}
            className="p2a-btn-emerald p2a-sm"
          >
            <IcoCheck className="h-3 w-3" />{" "}
            {applied ? "Applied ✓" : mode === "iac_to_diagram" ? "Approve & Apply Sync" : "Approve & Write Files"}
          </button>
        </div>
      </div>

      {mode === "iac_to_diagram" ? (
        <>
          {s2d.stale_candidates_preserved.length > 0 ? (
            <div className="rounded border p2a-bdr p2a-bg-s p-2 p2a-xs p2a-sub">
              Protected stale candidates (never auto-deleted):{" "}
              <span className="font-mono">{s2d.stale_candidates_preserved.join(", ")}</span>
            </div>
          ) : null}
          {ops.length === 0 ? (
            <p className="p2a-sm p2a-muted">No diagram topology operations required for this proposal.</p>
          ) : (
            <div className="flex flex-col gap-1.5">
              <div className="font-semibold p2a-sm p2a-sub">Planned Diagram Changes ({ops.length})</div>
              {ops.map((op, i) => {
                const s = summarizeTopologyOperation(op);
                const toneCls =
                  s.tone === "add"
                    ? "p2a-badge-success"
                    : s.tone === "edge"
                      ? "p2a-btn-accent"
                      : "rounded p2a-bg-ch p2a-sub";
                return (
                  <div
                    key={i}
                    className="flex items-center gap-2 rounded border p2a-bdr p2a-bg-s px-2.5 py-1.5"
                  >
                    <span className={`${toneCls} shrink-0 p2a-xs font-semibold ${s.tone === "update" ? "" : CLS_BADGE}`}>
                      {s.badge}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="truncate font-semibold p2a-sm p2a-txt">{s.title}</div>
                      <div className="truncate font-mono p2a-xs p2a-muted">{s.subtitle}</div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
          <details className="rounded border p2a-bdr p2a-bg-s p-2">
            <summary className="cursor-pointer p2a-xs font-semibold p2a-sub">
              View raw TopologyPatch JSON
            </summary>
            <IdeCodeView
              code={JSON.stringify(s2d.topology_patch, null, 2)}
              language="json"
              showLineNumbers
              compact
              className="mt-2 max-h-72 rounded"
            />
          </details>
        </>
      ) : (
        <>
          {!d2iSupported ? (
            <div className="flex items-start gap-2 rounded border p2a-bdr p2a-bg-s p-2.5 p2a-sm p2a-sub">
              <IcoAlert className="mt-0.5 h-4 w-4 shrink-0" />
              <div>
                {isCloudSource ? (
                  <>
                    <strong className="p2a-txt">Read-only live cloud comparison:</strong> Diagram → Cloud writeback is
                    disabled by safety policy. Only <strong>Cloud → Diagram</strong> sync can be applied.
                  </>
                ) : (
                  <>
                    <strong className="p2a-txt">Diagram → IaC disk write supports Terraform HCL (.tf) only:</strong>{" "}
                    Current source format is <span className="font-mono">{comparedKind}</span>. Switch format to
                    Terraform (.tf) to write files, or review the preview below.
                  </>
                )}
              </div>
            </div>
          ) : missingTargetForWrite ? (
            <div className="flex items-start gap-2 rounded border p2a-bdr p2a-bg-s p-2.5 p2a-sm p2a-sub">
              <IcoAlert className="mt-0.5 h-4 w-4 shrink-0" />
              <span>
                Select a workspace Terraform target file (e.g. <code className="font-mono">infra/main.tf</code>) to
                preview the exact files that will be written.
              </span>
            </div>
          ) : (
            <div className="rounded border p2a-bdr p2a-bg-s p-2.5">
              <div className="mb-1 font-semibold p2a-sm p2a-txt">
                Files to be written atomically ({targetFiles.length})
              </div>
              {targetFiles.length > 0 ? (
                <ul className="flex flex-wrap gap-1.5">
                  {targetFiles.map((f) => (
                    <li
                      key={f}
                      className="rounded border p2a-bdr p2a-bg-ch px-2 py-0.5 font-mono p2a-xs p2a-txt"
                    >
                      {f}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="p2a-xs p2a-muted">
                  Target path: <code className="font-mono">{selectedPath || "main.tf"}</code>
                </p>
              )}
            </div>
          )}

          {d2iOps.length > 0 ? (
            <div className="flex flex-wrap gap-1.5">
              {d2iOps.map((op, i) => {
                const rec = (op && typeof op === "object" ? op : {}) as Record<string, unknown>;
                const opName = String(rec.op ?? "change").replace(/_/g, " ");
                const addr = String(rec.terraform_address ?? rec.element_id ?? "");
                return (
                  <span
                    key={`${opName}-${addr}-${i}`}
                    className="rounded border p2a-bdr p2a-bg-s px-2 py-0.5 font-mono p2a-xs p2a-sub"
                  >
                    {opName}: {addr}
                  </span>
                );
              })}
            </div>
          ) : null}

          <IdeCodeView
            code={d2i.proposed_hcl_preview || "# No IaC changes."}
            language="hcl"
            showLineNumbers
            className="max-h-[28rem] rounded"
          />
        </>
      )}
    </div>
  );
};
