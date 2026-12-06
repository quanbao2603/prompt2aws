import React, { useEffect, useState } from "react";
import { DollarSign, Download } from "lucide-react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { WorkbenchApiPort } from "../../api/client";
import type { PricingReport } from "../../api/types";
import { EmptyWorkbenchNotice, WorkbenchError } from "./WorkbenchShared";

export interface PricingViewProps {
  api: WorkbenchApiPort;
  docId: string;
  activePageId?: string;
}

export const PricingWorkbenchView: React.FC<PricingViewProps> = ({ api, docId, activePageId }) => {
  const [report, setReport] = useState<PricingReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!docId) return undefined;
    let active = true;
    setError(null);
    void api
      .getPricingReport(docId)
      .then((r) => {
        if (active) setReport(r);
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [api, docId]);

  if (!docId) return <EmptyWorkbenchNotice title="Offline AWS Cost Estimator" />;
  if (error) return <WorkbenchError message={error} />;
  if (!report) {
    return (
      <div className="p-6 text-sm text-[var(--p2a-text-muted)]">
        Calculating offline AWS pricing...
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-[var(--p2a-surface-subtle)] p-5 text-[var(--p2a-text)]">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold">
            <DollarSign className="h-4 w-4 text-[#FF9900]" />
            Offline Monthly AWS Cost Estimate
          </h2>
          <p className="text-xs text-[var(--p2a-text-muted)]">
            Region: <strong>{report.region}</strong> · Snapshot: {report.effective_date} · Source:{" "}
            {report.price_source} · Confidence: {report.confidence}
            {activePageId ? ` · Page: ${activePageId}` : ""}
          </p>
        </div>
        <button
          type="button"
          onClick={() =>
            downloadTextFile(
              `${docId}.pricing.json`,
              JSON.stringify(report, null, 2),
              "application/json;charset=utf-8"
            )
          }
          className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1.5 text-xs font-semibold text-white hover:bg-slate-700"
        >
          <Download className="h-3.5 w-3.5" /> Download Report JSON
        </button>
      </div>

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div className="p2a-card rounded-xl border p-4 shadow-xs">
          <div className="text-xs font-medium text-[var(--p2a-text-muted)]">
            Monthly Min ({report.currency})
          </div>
          <div className="mt-1 text-2xl font-bold">${report.total_monthly_usd_min.toFixed(2)}</div>
        </div>
        <div className="p2a-card rounded-xl border-2 border-[#FF9900] p-4 shadow-xs">
          <div className="text-xs font-semibold text-[var(--p2a-accent-text)]">
            Estimated Monthly ({report.currency})
          </div>
          <div className="mt-1 text-2xl font-bold">${report.total_monthly_usd_est.toFixed(2)}</div>
        </div>
        <div className="p2a-card rounded-xl border p-4 shadow-xs">
          <div className="text-xs font-medium text-[var(--p2a-text-muted)]">
            Monthly Max ({report.currency})
          </div>
          <div className="mt-1 text-2xl font-bold">${report.total_monthly_usd_max.toFixed(2)}</div>
        </div>
      </div>

      <div className="p2a-card overflow-hidden rounded-xl border shadow-xs">
        <table className="w-full text-left text-xs">
          <thead className="border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-chip)] text-[var(--p2a-text-secondary)]">
            <tr>
              <th className="px-3 py-2">Node</th>
              <th className="px-3 py-2">Service</th>
              <th className="px-3 py-2 text-right">Min</th>
              <th className="px-3 py-2 text-right">Est / mo</th>
              <th className="px-3 py-2 text-right">Max</th>
              <th className="px-3 py-2">Assumption</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-[var(--p2a-border-subtle)]">
            {report.line_items.map((item) => (
              <tr key={item.node_id} className="hover:bg-[var(--p2a-surface-hover)]">
                <td className="px-3 py-2 font-medium">{item.label}</td>
                <td className="px-3 py-2 font-mono text-[var(--p2a-text-secondary)]">
                  {item.service_key}
                </td>
                <td className="px-3 py-2 text-right font-mono">
                  ${item.monthly_usd_min.toFixed(2)}
                </td>
                <td className="px-3 py-2 text-right font-mono font-semibold">
                  ${item.monthly_usd_est.toFixed(2)}
                </td>
                <td className="px-3 py-2 text-right font-mono">
                  ${item.monthly_usd_max.toFixed(2)}
                </td>
                <td className="px-3 py-2 text-[var(--p2a-text-muted)]">{item.assumption}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {report.unpriced_node_ids.length > 0 ? (
        <div className="p2a-btn-accent mt-4 rounded-lg border p-3 text-xs">
          <strong>Unpriced nodes ({report.unpriced_node_ids.length}):</strong>{" "}
          {report.unpriced_node_ids.join(", ")}
        </div>
      ) : null}
    </div>
  );
};

export default PricingWorkbenchView;
