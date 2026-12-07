import React from "react";

import type { HclValidationReport, IacImportPreviewResponse, ValidationReport } from "../api/types";
import { ModalShell } from "./ModalShell";
import { IcoAlert, IcoCheck, IcoCode } from "./SvgIcon";

export interface IacImportPreviewState {
  filename: string;
  content: string;
  kind: "terraform" | "terraform_json" | "cloudformation" | "ambiguous";
  candidates?: string[];
  reason?: string;
  response?: IacImportPreviewResponse;
}

interface IacImportPreviewModalProps {
  state: IacImportPreviewState | null;
  busy: boolean;
  onSelectKind: (kind: string) => void;
  onApprove: () => void;
  onClose: () => void;
}

const KIND_LABELS: Record<string, string> = {
  terraform: "Terraform HCL (.tf)",
  terraform_json: "Terraform JSON",
  cloudformation: "AWS CloudFormation / CDK",
  p2a_canonical: "Canonical prompt2aws (YAML / JSON)",
  ambiguous: "Select Format"
};

function formatWarning(w: string | { code?: string; element_id?: string; message?: string }): string {
  return typeof w === "string" ? w : `${w.code ? `[${w.code}] ` : ""}${w.message ?? w.element_id ?? "Warning"}`;
}

function extractValidationNotes(val?: ValidationReport | HclValidationReport | null): string[] {
  if (!val) return [];
  if ("issues" in val && Array.isArray(val.issues)) return val.issues.map((i) => `[${i.severity}] ${i.code}: ${i.message}`);
  if ("diagnostics" in val && Array.isArray(val.diagnostics)) return val.diagnostics.map((d) => `[${d.severity}] ${d.code}: ${d.message}`);
  return [];
}

export const IacImportPreviewModal: React.FC<IacImportPreviewModalProps> = ({
  state,
  busy,
  onSelectKind,
  onApprove,
  onClose
}) => {
  if (!state) return null;
  const res = state.response;
  const preview = res?.preview;
  const doc = preview?.document;
  const pageCount = doc?.pages?.length ?? 0;
  const totalNodes = doc?.pages?.reduce((sum, p) => sum + (p.topology?.nodes?.length ?? 0), 0) ?? 0;
  const mappedCount = preview?.mapped_count ?? totalNodes;
  const unmapped = preview?.unmapped_resources ?? preview?.unknown_resources ?? [];
  const notes = [...(preview?.warnings ?? []).map(formatWarning), ...extractValidationNotes(preview?.validation)];
  const pageLayouts = res?.page_layouts ?? [];
  const layoutReason = res?.layout_unavailable_reason;

  return (
    <ModalShell
      open
      onClose={onClose}
      ariaLabel="IaC Import Preview"
      closeLabel="Close IaC import preview"
      testId="iac-import-preview-modal"
      maxWidth="max-w-xl"
      icon={<IcoCode className="h-4 w-4 shrink-0 p2a-aws" />}
      title={
        <>
          <span className="truncate">Import Preview: {state.filename}</span>
          <span className="shrink-0 rounded bg-slate-900 px-1.5 py-0.5 font-mono p2a-xs font-semibold text-white">
            {KIND_LABELS[preview?.source_kind ?? state.kind] ?? state.kind}
          </span>
        </>
      }
      footer={
        <>
          <button type="button" onClick={onClose} className="p2a-btn-card px-3 py-1.5">
            Cancel
          </button>
          {res ? (
            <button type="button" disabled={busy} data-testid="iac-import-approve-btn" onClick={onApprove} className="p2a-btn-emerald px-3 py-1.5">
              <IcoCheck className="h-3.5 w-3.5" /> Approve &amp; Create Canvas
            </button>
          ) : null}
        </>
      }
    >
      <div className="p2a-s3 flex-1 overflow-y-auto p-4 text-xs">
          {!res ? (
            <div className="p2a-s3">
              <p className="p2a-sub">
                {state.reason ?? "File format is ambiguous. Select how to parse and preview this file:"}
              </p>
              <div className="flex flex-wrap gap-2">
                {(state.candidates ?? ["cloudformation", "terraform_json", "p2a_canonical"]).map((cand) => (
                  <button key={cand} type="button" disabled={busy} onClick={() => onSelectKind(cand)} className="p2a-card rounded-lg border px-3 py-2 text-xs font-semibold p2a-hb-aws disabled:opacity-40">
                    {KIND_LABELS[cand] ?? cand}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2 font-mono p2a-sm">
                <span className="p2a-badge-success rounded border px-2 py-0.5">{mappedCount} mapped resource(s)</span>
                <span className="p2a-card rounded border px-2 py-0.5">{pageCount} page(s)</span>
                <span className={`rounded border px-2 py-0.5 ${unmapped.length > 0 ? "p2a-btn-accent" : "p2a-card"}`}>
                  {unmapped.length} unmapped
                </span>
              </div>
              {layoutReason || pageLayouts.length === 0 ? (
                <div data-testid="iac-layout-unavailable" className="p2a-btn-accent flex items-start gap-2 rounded border px-3 py-2">
                  <IcoAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>
                    Layout preview unavailable
                    {layoutReason ? `: ${layoutReason}` : " (you can still create the canvas)."}
                  </span>
                </div>
              ) : null}
              {unmapped.length > 0 ? (
                <div className="p2a-card rounded-lg border p-2">
                  <div className="mb-1 flex items-center gap-1 font-semibold">
                    <IcoAlert className="h-3.5 w-3.5 text-amber-500" /> Unmapped Resources ({unmapped.length})
                  </div>
                  <ul className="p2a-s1 max-h-32 overflow-y-auto font-mono p2a-sm p2a-sub">
                    {unmapped.map((item, idx) => (
                      <li key={`${item.address ?? item.resource_type ?? idx}`}>
                        {item.address ?? item.resource_type ?? JSON.stringify(item)}
                        {item.resource_type && item.address ? ` (${item.resource_type})` : ""}
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
              {notes.length > 0 ? (
                <div className="p2a-card rounded-lg border p-2">
                  <div className="mb-1 font-semibold">Warnings &amp; Validation</div>
                  <ul className="p2a-s1 max-h-32 overflow-y-auto p2a-sm p2a-sub">
                    {notes.map((msg, idx) => <li key={`${idx}-${msg.slice(0, 24)}`}>{msg}</li>)}
                  </ul>
                </div>
              ) : null}
            </>
          )}
      </div>
    </ModalShell>
  );
};
