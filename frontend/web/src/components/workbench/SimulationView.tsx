import React, { useState } from "react";
import { Activity, AlertTriangle, Download, Play } from "lucide-react";

import { downloadTextFile } from "../../api/artifactDownload";
import type { WorkbenchApiPort } from "../../api/client";
import type { SimulationRun } from "../../api/types";
import { EmptyWorkbenchNotice, MetricCard, WorkbenchError } from "./WorkbenchShared";

export interface SimulationViewProps {
  api: WorkbenchApiPort;
  docId: string;
  highlightedBottlenecks: ReadonlySet<string>;
  onHighlightBottlenecks: (nodeIds: string[]) => void;
  onJumpToCanvas: () => void;
}

export const SimulationWorkbenchView: React.FC<SimulationViewProps> = ({
  api,
  docId,
  highlightedBottlenecks,
  onHighlightBottlenecks,
  onJumpToCanvas
}) => {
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
    <div className="flex h-full flex-col overflow-y-auto bg-[var(--p2a-surface-subtle)] p-5 text-[var(--p2a-text)]">
      <div className="p2a-card mb-4 flex flex-wrap items-end justify-between gap-3 rounded-xl border p-4 shadow-xs">
        <div className="flex flex-wrap items-end gap-3 text-xs">
          <div>
            <label className="mb-1 block font-semibold text-[var(--p2a-text-secondary)]">
              Deterministic Seed
            </label>
            <input
              type="number"
              value={seed}
              onChange={(e) => setSeed(Number(e.target.value) || 1)}
              className="p2a-input w-28 rounded border px-2 py-1.5 font-mono"
            />
          </div>
          <div>
            <label className="mb-1 block font-semibold text-[var(--p2a-text-secondary)]">
              Initial Requests
            </label>
            <input
              type="number"
              min={1}
              max={50000}
              value={requests}
              onChange={(e) => setRequests(Number(e.target.value) || 100)}
              className="p2a-input w-32 rounded border px-2 py-1.5 font-mono"
            />
          </div>
          <div>
            <label className="mb-1 block font-semibold text-[var(--p2a-text-secondary)]">
              Max Events Cap
            </label>
            <input
              type="number"
              min={100}
              max={500000}
              value={maxEvents}
              onChange={(e) => setMaxEvents(Number(e.target.value) || 50000)}
              className="p2a-input w-36 rounded border px-2 py-1.5 font-mono"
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

          <div className="p2a-card flex flex-wrap items-center justify-between gap-2 rounded-xl border p-4 text-xs shadow-xs">
            <div className="flex items-center gap-2">
              <AlertTriangle className="h-4 w-4 text-rose-500" />
              <span>
                <strong>Bottleneck Nodes:</strong>{" "}
                {bottlenecks.length > 0 ? bottlenecks.join(", ") : "None detected"}
              </span>
            </div>
            {bottlenecks.length > 0 ? (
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
            ) : null}
          </div>

          <div className="p2a-card rounded-xl border p-4 text-xs shadow-xs">
            <div className="mb-2 flex items-center justify-between gap-2">
              <div className="flex items-center gap-1.5 font-semibold">
                <Activity className="h-3.5 w-3.5 text-[#FF9900]" />
                Run Provenance &amp; Traces ({run.traces.length} sample(s))
              </div>
              <button
                type="button"
                onClick={() =>
                  downloadTextFile(
                    `${docId}.simulation.json`,
                    JSON.stringify(run, null, 2),
                    "application/json;charset=utf-8"
                  )
                }
                className="p2a-card inline-flex items-center gap-1 rounded border px-2.5 py-1 font-medium hover:bg-[var(--p2a-surface-hover)]"
              >
                <Download className="h-3.5 w-3.5" /> Download Run JSON
              </button>
            </div>
            <div className="text-[11px] text-[var(--p2a-text-muted)]">
              run_id: <span className="font-mono">{run.run_id}</span> · events:{" "}
              {run.metrics.events_processed} · cache_hits: {run.metrics.cache_hits ?? 0} ·
              throttles: {run.metrics.throttles ?? 0}
            </div>
          </div>
        </div>
      ) : (
        <div className="p2a-card rounded-xl border border-dashed p-8 text-center text-xs text-[var(--p2a-text-muted)]">
          Configure deterministic seed and event ceiling above, then click{" "}
          <strong>Run Bounded Simulation</strong>.
        </div>
      )}
    </div>
  );
};

export default SimulationWorkbenchView;
