import React, { useEffect, useMemo, useState } from "react";

import type { WorkbenchApiPort } from "../../api/client";
import type { SimulationRun } from "../../api/types";
import { IcoAlert } from "../SvgIcon";
import { EmptyWorkbenchNotice, JsonDownloadBtn, MetricCard, useWorkbenchTask, WorkbenchError } from "./WorkbenchShared";

export interface SimulationViewProps {
  api: WorkbenchApiPort;
  docId: string;
  docRevision?: number;
  cachedRun?: { key: string; run: SimulationRun } | null;
  onCacheRun?: (entry: { key: string; run: SimulationRun }) => void;
  highlightedBottlenecks: ReadonlySet<string>;
  onHighlightBottlenecks: (nodeIds: string[]) => void;
  onJumpToCanvas: () => void;
}

const percentile = (sorted: number[], p: number) =>
  sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(p * (sorted.length - 1)))] : 0;

export const SimulationWorkbenchView: React.FC<SimulationViewProps> = ({
  api,
  docId,
  docRevision = 0,
  cachedRun,
  onCacheRun,
  highlightedBottlenecks,
  onHighlightBottlenecks,
  onJumpToCanvas
}) => {
  const [seed, setSeed] = useState(42);
  const [requests, setRequests] = useState(250);
  const [maxEvents, setMaxEvents] = useState(50000);
  const cacheKey = `${docId}:${docRevision}`;
  const [run, setRun] = useState<SimulationRun | null>(cachedRun?.key === cacheKey ? cachedRun.run : null);
  const { busy: running, error, run: runTask } = useWorkbenchTask();

  useEffect(() => {
    if (cachedRun?.key === cacheKey) setRun(cachedRun.run);
  }, [cacheKey, cachedRun]);

  const bottlenecks = run?.metrics.bottleneck_node_ids ?? [];
  const nodeRows = useMemo(() => {
    if (!run) return [];
    const byNode = new Map<string, { latencies: number[]; errors: number }>();
    for (const t of run.traces) {
      const id = t.node_id ?? "unknown";
      const entry = byNode.get(id) ?? { latencies: [], errors: 0 };
      if (typeof t.latency_ms === "number") entry.latencies.push(t.latency_ms);
      if (t.outcome && t.outcome !== "ok" && t.outcome !== "hit") entry.errors += 1;
      byNode.set(id, entry);
    }
    const bSet = new Set(bottlenecks);
    for (const id of bSet) if (!byNode.has(id)) byNode.set(id, { latencies: [], errors: 0 });
    return Array.from(byNode.entries()).map(([nodeId, s]) => {
      const sorted = [...s.latencies].sort((a, b) => a - b);
      return {
        nodeId,
        samples: sorted.length,
        errors: s.errors,
        p50: percentile(sorted, 0.5),
        p95: percentile(sorted, 0.95),
        bottleneck: bSet.has(nodeId)
      };
    });
  }, [run, bottlenecks]);

  if (!docId) return <EmptyWorkbenchNotice title="Bounded Discrete-Event Simulation" />;

  const handleRun = () =>
    runTask(async () => {
      const res = await api.runSimulation(docId, { seed, initial_requests: requests, max_events: maxEvents });
      setRun(res);
      onCacheRun?.({ key: cacheKey, run: res });
    });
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
              <IcoAlert className="h-4 w-4 p2a-terr" />
              <span><strong>Bottleneck Nodes:</strong> {bottlenecks.length > 0 ? bottlenecks.join(", ") : "None detected"}</span>
            </div>
            {bottlenecks.length > 0 ? (
              <button
                type="button"
                onClick={() => highlightedBottlenecks.size > 0 ? onHighlightBottlenecks([]) : (onHighlightBottlenecks(bottlenecks), onJumpToCanvas())}
                className="rounded-md bg-red-600 px-3 py-1.5 font-semibold text-white hover:bg-red-700"
              >
                {highlightedBottlenecks.size > 0 ? "Clear Highlights" : "Highlight on Canvas"}
              </button>
            ) : null}
          </div>

          <div className="p2a-card rounded-lg border p-3 text-xs">
            <div className="mb-2 flex items-center justify-between gap-2">
              <div className="font-semibold">Traces ({run.traces.length})</div>
              <JsonDownloadBtn filename={`${docId}.simulation.json`} data={run} label="Run JSON" className="p2a-btn-card px-2" />
            </div>
            <div className="p2a-sm p2a-muted">
              run_id: <span className="font-mono">{run.run_id}</span> · events: {run.metrics.events_processed} · cache_hits: {run.metrics.cache_hits ?? 0} · throttles: {run.metrics.throttles ?? 0}
            </div>
            {nodeRows.length > 0 ? (
              <div className="mt-3 overflow-x-auto">
                <table data-testid="simulation-node-stats-table" className="w-full text-left p2a-xs">
                  <thead className="border-b p2a-bdr p2a-sub">
                    <tr>{["Node", "Samples", "p50", "p95", "Errors", "Status"].map((h, i) => <th key={h} className={`py-1 pr-2 ${i >= 1 && i <= 4 ? "text-right" : ""}`}>{h}</th>)}</tr>
                  </thead>
                  <tbody>
                    {nodeRows.map((r) => (
                      <tr key={r.nodeId} className="border-t p2a-bdr-s font-mono">
                        <td className="py-1 pr-2">{r.nodeId}</td>
                        {[r.samples, `${r.p50.toFixed(1)} ms`, `${r.p95.toFixed(1)} ms`, r.errors].map((v, j) => <td key={j} className="py-1 pr-2 text-right">{v}</td>)}
                        <td className="py-1 font-sans">{r.bottleneck ? <span className="p2a-badge-danger rounded px-1.5 py-0.5 font-semibold">Bottleneck</span> : "ok"}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : null}
            {run.traces.length > 0 ? (
              <div className="mt-3 max-h-60 overflow-auto">
                <table data-testid="simulation-traces-table" className="w-full text-left font-mono p2a-xs">
                  <thead className="border-b p2a-bdr p2a-sub">
                    <tr>{["Req", "Hop", "Node", "Outcome", "Latency"].map((h, i) => <th key={h} className={`py-1 pr-2 ${i === 4 ? "text-right" : ""}`}>{h}</th>)}</tr>
                  </thead>
                  <tbody>
                    {run.traces.slice(0, 50).map((t, i) => (
                      <tr key={i} className="border-t p2a-bdr-s">
                        {[t.request_id ?? i, t.hop ?? 0, t.node_id ?? "-", t.outcome ?? "ok"].map((v, j) => <td key={j} className="py-0.5 pr-2">{v}</td>)}
                        <td className="py-0.5 text-right">{t.latency_ms ?? 0} ms</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ) : null}
          </div>
        </div>
      ) : (
        <div className="p2a-card rounded-lg border border-dashed p-8 text-center text-xs p2a-muted">
          Set seed &amp; event ceiling above, then click <strong>Run Bounded Simulation</strong>.
        </div>
      )}
    </div>
  );
};

export default SimulationWorkbenchView;
