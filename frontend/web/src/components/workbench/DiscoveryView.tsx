import React, { useState } from "react";
import { Radar } from "lucide-react";

import type { WorkbenchApiPort } from "../../api/client";
import type { ArchitectureDocument, DiscoveryPreviewResponse } from "../../api/types";
import { WorkbenchError } from "./WorkbenchShared";

export interface DiscoveryViewProps {
  api: WorkbenchApiPort;
  activeDocId: string;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<void>;
}

export const DiscoveryWorkbenchView: React.FC<DiscoveryViewProps> = ({
  api,
  activeDocId,
  onApproveDiscoveredDoc
}) => {
  const [target, setTarget] = useState<"mock" | "ministack">("mock");
  const [region, setRegion] = useState("us-east-1");
  const [mergeActive, setMergeActive] = useState(false);
  const [preview, setPreview] = useState<DiscoveryPreviewResponse | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleRun = async () => {
    setBusy(true);
    setError(null);
    try {
      const res = await api.runDiscoveryPreview({
        target,
        region: region.trim() || "us-east-1",
        mergeIntoDocumentId: mergeActive && activeDocId ? activeDocId : undefined
      });
      setPreview(res);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-[var(--p2a-surface-subtle)] p-5 text-[var(--p2a-text)]">
      <div className="p2a-card mb-4 flex flex-wrap items-end justify-between gap-3 rounded-xl border p-4 text-xs shadow-xs">
        <div className="flex flex-wrap items-end gap-3">
          <div>
            <label className="mb-1 block font-semibold text-[var(--p2a-text-secondary)]">
              Discovery Target
            </label>
            <select
              value={target}
              onChange={(e) => setTarget(e.target.value as "mock" | "ministack")}
              className="p2a-input rounded border px-2.5 py-1.5"
            >
              <option value="mock" className="p2a-option">
                mock (Offline deterministic)
              </option>
              <option value="ministack" className="p2a-option">
                ministack (Local endpoint)
              </option>
            </select>
          </div>
          <div>
            <label className="mb-1 block font-semibold text-[var(--p2a-text-secondary)]">
              AWS Region
            </label>
            <input
              type="text"
              value={region}
              onChange={(e) => setRegion(e.target.value)}
              className="p2a-input w-32 rounded border px-2.5 py-1.5 font-mono"
            />
          </div>
          {activeDocId ? (
            <label className="flex items-center gap-1.5 pb-1.5 text-[var(--p2a-text-secondary)]">
              <input
                type="checkbox"
                checked={mergeActive}
                onChange={(e) => setMergeActive(e.target.checked)}
              />
              Merge into active doc (preserves pinned overrides)
            </label>
          ) : null}
        </div>
        <button
          type="button"
          disabled={busy}
          onClick={() => void handleRun()}
          className="inline-flex items-center gap-1.5 rounded-lg bg-[#232F3E] px-4 py-2 font-semibold text-white hover:bg-slate-800 disabled:opacity-40"
        >
          <Radar className="h-3.5 w-3.5 text-[#FF9900]" />
          {busy ? "Scanning..." : "Run Read-Only Discovery Preview"}
        </button>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      {preview ? (
        <div className="p2a-card space-y-3 rounded-xl border p-4 text-xs shadow-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-bold">
                Discovery Preview: {preview.proposed_document.meta.title}
              </h3>
              <p className="text-[var(--p2a-text-muted)]">
                requires_approval: <strong>{String(preview.requires_approval)}</strong> · Unknown
                resources: {preview.unknown_resource_ids.length} · Partial failures:{" "}
                {preview.partial_failures.length}
              </p>
            </div>
            <button
              type="button"
              disabled={busy}
              onClick={() => void onApproveDiscoveredDoc(preview.proposed_document)}
              className="rounded-lg bg-emerald-600 px-4 py-2 font-semibold text-white hover:bg-emerald-700"
            >
              Approve &amp; Save to Workspace
            </button>
          </div>

          <pre className="max-h-60 overflow-auto rounded-lg bg-[var(--p2a-code-bg)] p-3 font-mono text-[11px] text-emerald-300">
            {JSON.stringify(
              {
                merge_summary: preview.merge_summary,
                containers: preview.proposed_document.pages[0]?.topology?.containers?.length ?? 0,
                nodes: preview.proposed_document.pages[0]?.topology?.nodes?.length ?? 0,
                edges: preview.proposed_document.pages[0]?.topology?.edges?.length ?? 0,
                unknown_resource_ids: preview.unknown_resource_ids
              },
              null,
              2
            )}
          </pre>
        </div>
      ) : (
        <div className="p2a-card rounded-xl border border-dashed p-8 text-center text-xs text-[var(--p2a-text-muted)]">
          Discovery is strictly read-only and never overwrites your active document without explicit
          approval.
        </div>
      )}
    </div>
  );
};

export default DiscoveryWorkbenchView;
