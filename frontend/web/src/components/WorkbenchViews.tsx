import React, { useEffect, useState } from "react";
import {
  Activity,
  AlertTriangle,
  Check,
  Code2,
  Copy,
  DollarSign,
  Download,
  Play,
  Radar,
  ShieldAlert
} from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type {
  ArchitectureDocument,
  DiscoveryPreviewResponse,
  PricingReport,
  SimulationRun,
  TerraformBundle
} from "../api/types";

/* ─────────────────────────── 1. Terraform View ─────────────────────────── */

export const TerraformWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  docId: string;
}> = ({ api, docId }) => {
  const [bundle, setBundle] = useState<TerraformBundle | null>(null);
  const [activeFile, setActiveFile] = useState<string>("main.tf");
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!docId) return;
    let active = true;
    setError(null);
    void api
      .getTerraformBundle(docId)
      .then((b) => {
        if (!active) return;
        setBundle(b);
        const names = Object.keys(b.files);
        if (names.length > 0 && !b.files[activeFile]) {
          setActiveFile(names.includes("main.tf") ? "main.tf" : names[0]);
        }
      })
      .catch((err: unknown) => {
        if (active) setError(err instanceof Error ? err.message : String(err));
      });
    return () => {
      active = false;
    };
  }, [api, docId, activeFile]);

  if (!docId) {
    return <EmptyWorkbenchNotice title="Terraform HCL Baseline" />;
  }
  if (error) {
    return <WorkbenchError message={error} />;
  }
  if (!bundle) {
    return <div className="p-6 text-sm text-slate-500">Generating deterministic Terraform HCL...</div>;
  }

  const fileNames = Object.keys(bundle.files);
  const content = bundle.files[activeFile] ?? "";

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(content);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // Clipboard unavailable in restricted context.
    }
  };

  const handleDownload = () => {
    const blob = new Blob([content], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = activeFile;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="flex h-full flex-col bg-white p-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold text-slate-900">
            <Code2 className="h-4 w-4 text-[#FF9900]" />
            Terraform HCL Baseline (Offline Preview)
          </h2>
          <p className="text-xs text-slate-500">
            Mapped: {bundle.mapped_resources.length} resource(s) · Unmapped: {bundle.unmapped_ids.length} ·
            Revision r{bundle.provenance.document_revision}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <span className="inline-flex items-center gap-1 rounded-full bg-amber-100 px-2.5 py-1 text-[11px] font-semibold text-amber-900">
            <ShieldAlert className="h-3.5 w-3.5" />
            requires_approval: true (No auto-apply)
          </span>
          <button
            type="button"
            onClick={() => void handleCopy()}
            className="inline-flex items-center gap-1 rounded border border-slate-300 px-2.5 py-1 text-xs font-medium hover:bg-slate-50"
          >
            {copied ? <Check className="h-3.5 w-3.5 text-emerald-600" /> : <Copy className="h-3.5 w-3.5" />}
            {copied ? "Copied" : "Copy"}
          </button>
          <button
            type="button"
            onClick={handleDownload}
            className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1 text-xs font-semibold text-white hover:bg-slate-700"
          >
            <Download className="h-3.5 w-3.5" /> Download {activeFile}
          </button>
        </div>
      </div>

      <div className="mb-2 flex gap-1 border-b border-slate-200">
        {fileNames.map((name) => (
          <button
            key={name}
            type="button"
            onClick={() => setActiveFile(name)}
            className={`rounded-t-md px-3 py-1.5 font-mono text-xs font-medium ${
              activeFile === name
                ? "border border-b-0 border-slate-200 bg-slate-900 text-amber-300"
                : "text-slate-600 hover:bg-slate-100"
            }`}
          >
            {name}
          </button>
        ))}
      </div>

      <pre className="min-h-0 flex-1 overflow-auto rounded-lg bg-slate-950 p-4 font-mono text-xs leading-relaxed text-slate-100">
        {content}
      </pre>
    </div>
  );
};

/* ─────────────────────────── 2. Pricing View ─────────────────────────── */

export const PricingWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  docId: string;
}> = ({ api, docId }) => {
  const [report, setReport] = useState<PricingReport | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!docId) return;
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
  if (!report) return <div className="p-6 text-sm text-slate-500">Calculating offline AWS pricing...</div>;

  const handleDownloadJson = () => {
    const blob = new Blob([JSON.stringify(report, null, 2)], { type: "application/json;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${docId}.pricing.json`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-slate-50 p-5">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="flex items-center gap-2 text-base font-bold text-slate-900">
            <DollarSign className="h-4 w-4 text-[#FF9900]" />
            Offline Monthly AWS Cost Estimate
          </h2>
          <p className="text-xs text-slate-500">
            Region: <strong>{report.region}</strong> · Snapshot: {report.effective_date} · Source:{" "}
            {report.price_source} · Confidence: {report.confidence}
          </p>
        </div>
        <button
          type="button"
          onClick={handleDownloadJson}
          className="inline-flex items-center gap-1 rounded bg-[#232F3E] px-2.5 py-1.5 text-xs font-semibold text-white hover:bg-slate-700"
        >
          <Download className="h-3.5 w-3.5" /> Download Report JSON
        </button>
      </div>

      <div className="mb-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="text-xs font-medium text-slate-500">Monthly Min ({report.currency})</div>
          <div className="mt-1 text-2xl font-bold text-slate-800">
            ${report.total_monthly_usd_min.toFixed(2)}
          </div>
        </div>
        <div className="rounded-xl border-2 border-[#FF9900] bg-white p-4 shadow-xs">
          <div className="text-xs font-semibold text-amber-700">Estimated Monthly ({report.currency})</div>
          <div className="mt-1 text-2xl font-bold text-slate-950">
            ${report.total_monthly_usd_est.toFixed(2)}
          </div>
        </div>
        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="text-xs font-medium text-slate-500">Monthly Max ({report.currency})</div>
          <div className="mt-1 text-2xl font-bold text-slate-800">
            ${report.total_monthly_usd_max.toFixed(2)}
          </div>
        </div>
      </div>

      <div className="rounded-xl border border-slate-200 bg-white shadow-xs overflow-hidden">
        <table className="w-full text-left text-xs">
          <thead className="border-b border-slate-200 bg-slate-100 text-slate-600">
            <tr>
              <th className="px-3 py-2">Node</th>
              <th className="px-3 py-2">Service</th>
              <th className="px-3 py-2 text-right">Min</th>
              <th className="px-3 py-2 text-right">Est / mo</th>
              <th className="px-3 py-2 text-right">Max</th>
              <th className="px-3 py-2">Assumption</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {report.line_items.map((item) => (
              <tr key={item.node_id} className="hover:bg-slate-50">
                <td className="px-3 py-2 font-medium text-slate-900">{item.label}</td>
                <td className="px-3 py-2 font-mono text-slate-600">{item.service_key}</td>
                <td className="px-3 py-2 text-right font-mono">${item.monthly_usd_min.toFixed(2)}</td>
                <td className="px-3 py-2 text-right font-mono font-semibold text-slate-900">
                  ${item.monthly_usd_est.toFixed(2)}
                </td>
                <td className="px-3 py-2 text-right font-mono">${item.monthly_usd_max.toFixed(2)}</td>
                <td className="px-3 py-2 text-slate-500">{item.assumption}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {report.unpriced_node_ids.length > 0 ? (
        <div className="mt-4 rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-900">
          <strong>Unpriced nodes ({report.unpriced_node_ids.length}):</strong>{" "}
          {report.unpriced_node_ids.join(", ")}
        </div>
      ) : null}
    </div>
  );
};

/* ─────────────────────────── 3. Simulation View ─────────────────────────── */

export const SimulationWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  docId: string;
  highlightedBottlenecks: ReadonlySet<string>;
  onHighlightBottlenecks: (nodeIds: string[]) => void;
  onJumpToCanvas: () => void;
}> = ({ api, docId, highlightedBottlenecks, onHighlightBottlenecks, onJumpToCanvas }) => {
  const [seed, setSeed] = useState(42);
  const [requests, setRequests] = useState(250);
  const [maxEvents, setMaxEvents] = useState(50000);
  const [run, setRun] = useState<SimulationRun | null>(null);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string | null>(null);

  if (!docId) return <EmptyWorkbenchNotice title="Bounded Discrete-Event Simulation" />;

  const handleRun = async () => {
    setRunning(true);
    setError(null);
    try {
      const res = await api.runSimulation(docId, {
        seed,
        initial_requests: requests,
        max_events: maxEvents
      });
      setRun(res);
    } catch (err: unknown) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setRunning(false);
    }
  };

  const bottlenecks = run?.metrics.bottleneck_node_ids ?? [];

  return (
    <div className="flex h-full flex-col overflow-y-auto bg-slate-50 p-5">
      <div className="mb-4 flex flex-wrap items-end justify-between gap-3 rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
        <div className="flex flex-wrap items-end gap-3 text-xs">
          <div>
            <label className="mb-1 block font-semibold text-slate-600">Deterministic Seed</label>
            <input
              type="number"
              value={seed}
              onChange={(e) => setSeed(Number(e.target.value) || 1)}
              className="w-28 rounded border border-slate-300 px-2 py-1.5 font-mono"
            />
          </div>
          <div>
            <label className="mb-1 block font-semibold text-slate-600">Initial Requests</label>
            <input
              type="number"
              min={1}
              max={50000}
              value={requests}
              onChange={(e) => setRequests(Number(e.target.value) || 100)}
              className="w-32 rounded border border-slate-300 px-2 py-1.5 font-mono"
            />
          </div>
          <div>
            <label className="mb-1 block font-semibold text-slate-600">Max Events Cap</label>
            <input
              type="number"
              min={100}
              max={500000}
              value={maxEvents}
              onChange={(e) => setMaxEvents(Number(e.target.value) || 50000)}
              className="w-36 rounded border border-slate-300 px-2 py-1.5 font-mono"
            />
          </div>
        </div>
        <button
          type="button"
          disabled={running}
          onClick={() => void handleRun()}
          className="inline-flex items-center gap-1.5 rounded-lg bg-[#232F3E] px-4 py-2 text-xs font-semibold text-white hover:bg-slate-800 disabled:opacity-40"
        >
          <Play className="h-3.5 w-3.5 text-[#FF9900]" />
          {running ? "Simulating..." : "Run Bounded Simulation"}
        </button>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      {run ? (
        <div className="space-y-4">
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            <MetricCard label="p50 Latency" value={`${run.metrics.p50_latency_ms ?? 0} ms`} />
            <MetricCard label="p95 Latency" value={`${run.metrics.p95_latency_ms ?? 0} ms`} />
            <MetricCard label="p99 Latency" value={`${run.metrics.p99_latency_ms ?? 0} ms`} />
            <MetricCard
              label="Completed / Errors"
              value={`${run.metrics.completed_requests ?? 0} / ${run.metrics.errors ?? 0}`}
            />
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-slate-200 bg-white p-4 text-xs shadow-xs">
            <div className="flex items-center gap-2">
              <AlertTriangle className="h-4 w-4 text-rose-600" />
              <span>
                <strong>Bottleneck Nodes:</strong>{" "}
                {bottlenecks.length > 0 ? bottlenecks.join(", ") : "None detected"}
              </span>
            </div>
            {bottlenecks.length > 0 ? (
              <div className="flex gap-2">
                <button
                  type="button"
                  onClick={() => {
                    if (highlightedBottlenecks.size > 0) {
                      onHighlightBottlenecks([]);
                    } else {
                      onHighlightBottlenecks(bottlenecks);
                      onJumpToCanvas();
                    }
                  }}
                  className="rounded-md bg-rose-600 px-3 py-1.5 font-semibold text-white hover:bg-rose-700"
                >
                  {highlightedBottlenecks.size > 0
                    ? "Clear Canvas Highlights"
                    : "Highlight on Canvas"}
                </button>
              </div>
            ) : null}
          </div>

          <div className="rounded-xl border border-slate-200 bg-white p-4 text-xs shadow-xs">
            <div className="mb-2 flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 font-semibold text-slate-800">
                <Activity className="h-3.5 w-3.5 text-[#FF9900]" />
                Run Provenance &amp; Traces ({run.traces.length} sample(s))
              </div>
              <button
                type="button"
                onClick={() => {
                  const blob = new Blob([JSON.stringify(run, null, 2)], { type: "application/json;charset=utf-8" });
                  const url = URL.createObjectURL(blob);
                  const a = document.createElement("a");
                  a.href = url;
                  a.download = `${docId}.simulation.json`;
                  document.body.appendChild(a);
                  a.click();
                  a.remove();
                  URL.revokeObjectURL(url);
                }}
                className="inline-flex items-center gap-1 rounded border border-slate-300 px-2.5 py-1 font-medium hover:bg-slate-50"
              >
                <Download className="h-3.5 w-3.5" /> Download Run JSON
              </button>
            </div>
            <div className="text-[11px] text-slate-500">
              run_id: <span className="font-mono">{run.run_id}</span> · events:{" "}
              {run.metrics.events_processed} · cache_hits: {run.metrics.cache_hits ?? 0} · throttles:{" "}
              {run.metrics.throttles ?? 0}
            </div>
          </div>
        </div>
      ) : (
        <div className="rounded-xl border border-dashed border-slate-300 bg-white p-8 text-center text-xs text-slate-500">
          Configure deterministic seed and event ceiling above, then click <strong>Run Bounded Simulation</strong>.
        </div>
      )}
    </div>
  );
};

/* ─────────────────────────── 4. Discovery View ─────────────────────────── */

export const DiscoveryWorkbenchView: React.FC<{
  api: LocalCanvasApiClient;
  activeDocId: string;
  onApproveDiscoveredDoc: (doc: ArchitectureDocument) => Promise<void>;
}> = ({ api, activeDocId, onApproveDiscoveredDoc }) => {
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
    <div className="flex h-full flex-col overflow-y-auto bg-slate-50 p-5">
      <div className="mb-4 flex flex-wrap items-end justify-between gap-3 rounded-xl border border-slate-200 bg-white p-4 shadow-xs text-xs">
        <div className="flex flex-wrap items-end gap-3">
          <div>
            <label className="mb-1 block font-semibold text-slate-600">Discovery Target</label>
            <select
              value={target}
              onChange={(e) => setTarget(e.target.value as "mock" | "ministack")}
              className="rounded border border-slate-300 bg-white px-2.5 py-1.5"
            >
              <option value="mock">mock (Offline deterministic)</option>
              <option value="ministack">ministack (Local endpoint)</option>
            </select>
          </div>
          <div>
            <label className="mb-1 block font-semibold text-slate-600">AWS Region</label>
            <input
              type="text"
              value={region}
              onChange={(e) => setRegion(e.target.value)}
              className="w-32 rounded border border-slate-300 px-2.5 py-1.5 font-mono"
            />
          </div>
          {activeDocId ? (
            <label className="flex items-center gap-1.5 pb-1.5 text-slate-700">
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
        <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-4 text-xs shadow-xs">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-sm font-bold text-slate-900">
                Discovery Preview: {preview.proposed_document.meta.title}
              </h3>
              <p className="text-slate-500">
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

          <pre className="max-h-60 overflow-auto rounded-lg bg-slate-950 p-3 font-mono text-[11px] text-emerald-300">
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
        <div className="rounded-xl border border-dashed border-slate-300 bg-white p-8 text-center text-xs text-slate-500">
          Discovery is strictly read-only and never overwrites your active document without explicit approval.
        </div>
      )}
    </div>
  );
};

const MetricCard: React.FC<{ label: string; value: string }> = ({ label, value }) => (
  <div className="rounded-xl border border-slate-200 bg-white p-3.5 shadow-xs">
    <div className="text-[11px] font-medium text-slate-500">{label}</div>
    <div className="mt-1 font-mono text-lg font-bold text-slate-900">{value}</div>
  </div>
);

const EmptyWorkbenchNotice: React.FC<{ title: string }> = ({ title }) => (
  <div className="flex h-full items-center justify-center p-8 text-center text-sm text-slate-500">
    Load a sample or import a document to inspect <strong>&nbsp;{title}</strong>.
  </div>
);

const WorkbenchError: React.FC<{ message: string }> = ({ message }) => (
  <div className="m-4 rounded-lg border border-red-200 bg-red-50 p-3 text-xs text-red-800">
    <strong>Error:</strong> {message}
  </div>
);
