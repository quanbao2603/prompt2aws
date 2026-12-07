import React, { useState } from "react";

import type { WorkbenchApiPort } from "../../api/client";
import type { SimulationRun } from "../../api/types";
import { IcoAlert } from "../SvgIcon";
import { EmptyWorkbenchNotice, JsonDownloadBtn, MetricCard, useWorkbenchTask, WorkbenchError } from "./WorkbenchShared";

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
  const { busy: running, error, run: runTask } = useWorkbenchTask();

  if (!docId) return <EmptyWorkbenchNotice title="Bounded Discrete-Event Simulation" />;

  const handleRun = () =>
    runTask(async () => setRun(await api.runSimulation(docId, { seed, initial_requests: requests, max_events: maxEvents })));

  const bottlenecks = run?.metrics.bottleneck_node_ids ?? [];
  const simFields = [
    ["Deterministic Seed", seed, (v: number) => setSeed(v || 1), "w-28", undefined, undefined],
    ["Initial Requests", requests, (v: number) => setRequests(v || 100), "w-32", 1, 50000],
    ["Max Events Cap", maxEvents, (v: number) => setMaxEvents(v || 50000), "w-36", 100, 500000]
  ] as const;

  return (
    <div className="p2a-view">
      <div className="p2a-card mb-4 flex flex-wrap items-end justify-between gap-3 rounded-lg border p-3">
        <div className="flex flex-wrap items-end gap-3 text-xs">
          {simFields.map(([lbl, val, onChg, w, min, max]) => (
            <div key={lbl}>
              <label className="p2a-lbl mb-1 font-semibold">{lbl}</label>
              <input type="number" min={min} max={max} value={val} onChange={(e) => onChg(Number(e.target.value))} className={`p2a-input ${w} rounded border px-2 py-1.5 font-mono`} />
            </div>
          ))}
        </div>
        <button type="button" disabled={running} onClick={() => void handleRun()} className="p2a-btn-navy rounded-lg px-4 py-2">
          {running ? "Simulating..." : "Run Bounded Simulation"}
        </button>
      </div>

      {error ? <WorkbenchError message={error} /> : null}

      {run ? (
        <div className="p2a-s3">
          <div className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {([
              ["p50 Latency", `${run.metrics.p50_latency_ms ?? 0} ms`],
              ["p95 Latency", `${run.metrics.p95_latency_ms ?? 0} ms`],
              ["p99 Latency", `${run.metrics.p99_latency_ms ?? 0} ms`],
              ["Completed / Errors", `${run.metrics.completed_requests ?? 0} / ${run.metrics.errors ?? 0}`]
            ] as const).map(([l, v]) => <MetricCard key={l} label={l} value={v} />)}
          </div>

          <div className="p2a-card flex flex-wrap items-center justify-between gap-2 rounded-lg border p-3 text-xs">
            <div className="flex items-center gap-2">
              <IcoAlert className="h-4 w-4 text-red-500" />
              <span><strong>Bottleneck Nodes:</strong> {bottlenecks.length > 0 ? bottlenecks.join(", ") : "None detected"}</span>
            </div>
            {bottlenecks.length > 0 ? (
              <button
                type="button"
                onClick={() => highlightedBottlenecks.size > 0 ? onHighlightBottlenecks([]) : (onHighlightBottlenecks(bottlenecks), onJumpToCanvas())}
                className="rounded-md bg-red-600 px-3 py-1.5 font-semibold text-white hover:bg-red-700"
              >
                {highlightedBottlenecks.size > 0 ? "Clear Canvas Highlights" : "Highlight on Canvas"}
              </button>
            ) : null}
          </div>

          <div className="p2a-card rounded-lg border p-3 text-xs">
            <div className="mb-2 flex items-center justify-between gap-2">
              <div className="font-semibold">
                Run Provenance &amp; Traces ({run.traces.length} sample(s))
              </div>
              <JsonDownloadBtn filename={`${docId}.simulation.json`} data={run} label="Download Run JSON" className="p2a-btn-card px-2" />
            </div>
            <div className="p2a-sm p2a-muted">
              run_id: <span className="font-mono">{run.run_id}</span> · events: {run.metrics.events_processed} · cache_hits: {run.metrics.cache_hits ?? 0} · throttles: {run.metrics.throttles ?? 0}
            </div>
          </div>
        </div>
      ) : (
        <div className="p2a-card rounded-lg border border-dashed p-8 text-center text-xs p2a-muted">
          Configure deterministic seed and event ceiling above, then click <strong>Run Bounded Simulation</strong>.
        </div>
      )}
    </div>
  );
};

export default SimulationWorkbenchView;
