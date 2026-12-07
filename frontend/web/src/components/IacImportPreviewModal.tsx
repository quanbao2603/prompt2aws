import React from "react";
import { AlertTriangle, Check, FileCode2, Info, X } from "lucide-react";

import type { HclValidationReport, IacImportPreviewResponse, ValidationReport } from "../api/types";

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
    <div
      role="dialog"
      aria-modal="true"
      aria-label="IaC Import Preview"
      data-testid="iac-import-preview-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/55 p-4"
    >
      <div className="p2a-panel flex max-h-[84vh] w-full max-w-xl flex-col rounded-xl border shadow-2xl">
        <div className="flex items-center justify-between border-b border-[var(--p2a-border)] px-4 py-3">
          <div className="flex min-w-0 items-center gap-2 font-bold">
            <FileCode2 className="h-4 w-4 shrink-0 text-[#FF9900]" />
            <span className="truncate">Import Preview: {state.filename}</span>
            <span className="shrink-0 rounded bg-slate-900 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-white">
              {KIND_LABELS[preview?.source_kind ?? state.kind] ?? state.kind}
            </span>
          </div>
          <button type="button" onClick={onClose} aria-label="Close IaC import preview" className="rounded p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]">
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex-1 space-y-3 overflow-y-auto p-4 text-xs">
          {!res ? (
            <div className="space-y-3">
              <p className="text-[var(--p2a-text-secondary)]">
                {state.reason ?? "File format is ambiguous. Select how to parse and preview this file:"}
              </p>
              <div className="flex flex-wrap gap-2">
                {(state.candidates ?? ["cloudformation", "terraform_json", "p2a_canonical"]).map((cand) => (
                  <button key={cand} type="button" disabled={busy} onClick={() => onSelectKind(cand)} className="p2a-card rounded-lg border px-3 py-2 text-xs font-semibold hover:border-[#FF9900] disabled:opacity-40">
                    {KIND_LABELS[cand] ?? cand}
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2 font-mono text-[11px]">
                <span className="p2a-badge-success rounded border px-2 py-0.5">{mappedCount} mapped resource(s)</span>
                <span className="p2a-card rounded border px-2 py-0.5">{pageCount} page(s)</span>
                <span className={`rounded border px-2 py-0.5 ${unmapped.length > 0 ? "p2a-btn-accent" : "p2a-card"}`}>
                  {unmapped.length} unmapped
                </span>
              </div>
              {layoutReason || pageLayouts.length === 0 ? (
                <div data-testid="iac-layout-unavailable" className="p2a-btn-accent flex items-start gap-2 rounded border px-3 py-2">
                  <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>
                    Layout preview unavailable
                    {layoutReason ? `: ${layoutReason}` : " (you can still create the canvas)."}
                  </span>
                </div>
              ) : null}
              {unmapped.length > 0 ? (
                <div className="p2a-card rounded-lg border p-2.5">
                  <div className="mb-1 flex items-center gap-1 font-semibold">
                    <AlertTriangle className="h-3.5 w-3.5 text-amber-500" />
                    Unmapped Resources ({unmapped.length})
                  </div>
                  <ul className="max-h-32 space-y-1 overflow-y-auto font-mono text-[11px] text-[var(--p2a-text-secondary)]">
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
                <div className="p2a-card rounded-lg border p-2.5">
                  <div className="mb-1 font-semibold">Warnings &amp; Validation</div>
                  <ul className="max-h-32 space-y-1 overflow-y-auto text-[11px] text-[var(--p2a-text-secondary)]">
                    {notes.map((msg, idx) => (
                      <li key={`${idx}-${msg.slice(0, 24)}`}>{msg}</li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-[var(--p2a-border)] px-4 py-3">
          <button type="button" onClick={onClose} className="p2a-card rounded-md border px-3 py-1.5 text-xs font-medium">
            Cancel
          </button>
          {res ? (
            <button type="button" disabled={busy} data-testid="iac-import-approve-btn" onClick={onApprove} className="inline-flex items-center gap-1.5 rounded-md bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-emerald-700 disabled:opacity-40">
              <Check className="h-3.5 w-3.5" /> Approve &amp; Create Canvas
            </button>
          ) : null}
        </div>
      </div>
    </div>
  );
};
