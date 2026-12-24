import React, { useMemo, useState } from "react";

import type { SimulationNodeStat, SimulationRun } from "../../../api/types";
import { IcoAlert, IcoCheck } from "../../SvgIcon";

const percentile = (sorted: number[], p: number) =>
  sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(p * (sorted.length - 1)))] : 0;

const fmtCount = (n: number) => Number.isFinite(n) ? n.toLocaleString("en-US") : "0";

function fmtLatency(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "0 ms";
  if (ms >= 1000) return `${(ms / 1000).toFixed(2)} s`;
  return `${ms >= 100 ? ms.toFixed(1) : ms.toFixed(2)} ms`;
}

function outcomeTone(outcome: string): string {
  const o = outcome.toLowerCase();
  if (o === "ok" || o === "hit") return "p2a-badge-success";
  if (o === "queue_overflow" || o === "error" || o === "throttled") return "p2a-badge-danger";
  return "p2a-chip";
}

type SortMode = "bottleneck" | "p95" | "visits" | "pressure";
type TraceFilter = "all" | "errors" | "ok";

export interface SimulationResultsGridProps {
  run: SimulationRun;
  labelFor: (nodeId: string) => string;
  highlightedBottlenecks: ReadonlySet<string>;
  onToggleHighlightAll: () => void;
  onHighlightOne: (nodeId: string) => void;
  onTuneNode?: (nodeId: string) => void;
}

export const SimulationResultsGrid: React.FC<SimulationResultsGridProps> = ({
  run,
  labelFor,
  highlightedBottlenecks,
  onToggleHighlightAll,
  onHighlightOne,
  onTuneNode
}) => {
  const [sortMode, setSortMode] = useState<SortMode>("bottleneck");
  const [traceFilter, setTraceFilter] = useState<TraceFilter>("all");

  const bottlenecks = useMemo(() => run.metrics.bottleneck_node_ids ?? [], [run]);
  const engineStats = run.metrics.node_stats;

  const nodeRows: SimulationNodeStat[] = useMemo(() => {
    let base: SimulationNodeStat[];
    if (Array.isArray(engineStats) && engineStats.length > 0) {
      base = engineStats.map((s) => ({ ...s, is_bottleneck: s.is_bottleneck || bottlenecks.includes(s.node_id) }));
    } else {
      // Legacy fallback for older cached runs without `node_stats`.
      const byNode = new Map<string, { latencies: number[]; errors: number }>();
      for (const t of run.traces) {
        const id = t.node_id ?? "unknown";
        const entry = byNode.get(id) ?? { latencies: [], errors: 0 };
        if (typeof t.latency_ms === "number") entry.latencies.push(t.latency_ms);
        if (t.outcome && t.outcome !== "ok" && t.outcome !== "hit") entry.errors += 1;
        byNode.set(id, entry);
      }
      for (const id of bottlenecks) if (!byNode.has(id)) byNode.set(id, { latencies: [], errors: 0 });
      base = Array.from(byNode.entries()).map(([nodeId, s]) => {
        const sorted = [...s.latencies].sort((a, b) => a - b);
        const p50 = percentile(sorted, 0.5);
        const p95 = percentile(sorted, 0.95);
        return {
          node_id: nodeId,
          visits: sorted.length,
          errors: s.errors,
          throttles: 0,
          queue_drops: 0,
          cache_hits: 0,
          max_queue_depth: 0,
          avg_queue_wait_ms: 0,
          p50_latency_ms: p50,
          p95_latency_ms: p95,
          bottleneck_score: p95 * 0.15 + s.errors * 2,
          is_bottleneck: bottlenecks.includes(nodeId),
          bottleneck_reason: bottlenecks.includes(nodeId) ? "Flagged by traffic hotspot" : null
        };
      });
    }
    const rows = [...base];
    if (sortMode === "p95") rows.sort((a, b) => b.p95_latency_ms - a.p95_latency_ms || b.visits - a.visits);
    else if (sortMode === "visits") rows.sort((a, b) => b.visits - a.visits || b.p95_latency_ms - a.p95_latency_ms);
    else if (sortMode === "pressure") {
      rows.sort((a, b) => (b.throttles + b.errors + b.queue_drops) - (a.throttles + a.errors + a.queue_drops) || b.p95_latency_ms - a.p95_latency_ms);
    } else {
      rows.sort((a, b) => Number(b.is_bottleneck) - Number(a.is_bottleneck) || b.bottleneck_score - a.bottleneck_score || b.p95_latency_ms - a.p95_latency_ms);
    }
    return rows;
  }, [engineStats, bottlenecks, run.traces, sortMode]);

  const maxP95 = useMemo(() => Math.max(1, ...nodeRows.map((r) => r.p95_latency_ms)), [nodeRows]);
  const reasonMap = useMemo(() => {
    const m = new Map<string, string>();
    for (const r of nodeRows) if (r.bottleneck_reason) m.set(r.node_id, r.bottleneck_reason);
    return m;
  }, [nodeRows]);

  const traceCounts = useMemo(() => {
    const traces = run.traces ?? [];
    let errors = 0;
    for (const t of traces) {
      if (t.outcome && t.outcome !== "ok" && t.outcome !== "hit") errors += 1;
    }
    return { all: traces.length, errors, ok: traces.length - errors };
  }, [run.traces]);

  const filteredTraces = useMemo(() => {
    const traces = run.traces ?? [];
    if (traceFilter === "errors") return traces.filter((t) => t.outcome && t.outcome !== "ok" && t.outcome !== "hit");
    if (traceFilter === "ok") return traces.filter((t) => !t.outcome || t.outcome === "ok" || t.outcome === "hit");
    return traces;
  }, [run.traces, traceFilter]);

  const initialRequests = run.metrics.initial_requests ?? 0;
  const completed = run.metrics.completed_requests ?? 0;
  const errorsTotal = run.metrics.errors ?? 0;
  const fanOutFactor = run.metrics.fan_out_factor ?? 0;
  const uniqueOk = run.metrics.unique_requests_completed;
  const routingLabel = run.metrics.routing_mode === "single_path" ? "Single-Path" : "Fan-Out";
  const totalOutcomes = completed + errorsTotal;
  const successPct = totalOutcomes > 0 ? Math.round((completed / totalOutcomes) * 100) : 100;
  const p95Val = run.metrics.p95_latency_ms ?? 0;
  const p95Tone = p95Val >= 1000 ? "p2a-badge-danger" : p95Val >= 300 ? "p2a-btn-accent" : "p2a-badge-success";
  const p95Label = p95Val >= 1000 ? "Slow" : p95Val >= 300 ? "Moderate" : "Fast";

  return (
    <div className="p2a-s3">
      {/* 4 Semantic KPI Cards */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <div className="p2a-card rounded-xl border p-3.5">
          <div className="p2a-xs font-medium p2a-muted">Median Latency (p50)</div>
          <div className="mt-1 font-mono text-xl font-bold p2a-txt">{fmtLatency(run.metrics.p50_latency_ms ?? 0)}</div>
          <div className="mt-1 font-mono p2a-xs p2a-muted">{run.metrics.p50_latency_ms ?? 0} ms raw</div>
        </div>
        <div className="p2a-card rounded-xl border p-3.5">
          <div className="flex items-center justify-between gap-2">
            <span className="p2a-xs font-medium p2a-muted">Tail Latency (p95)</span>
            <span className={`rounded border px-1.5 py-0.5 p2a-xs font-semibold ${p95Tone}`}>{p95Label}</span>
          </div>
          <div className="mt-1 font-mono text-xl font-bold p2a-txt">{fmtLatency(p95Val)}</div>
          <div className="mt-1 font-mono p2a-xs p2a-muted">p99: {fmtLatency(run.metrics.p99_latency_ms ?? 0)}</div>
        </div>
        <div className="p2a-card rounded-xl border p-3.5" data-testid="sim-kpi-completion">
          <div className="flex items-center justify-between gap-2">
            <span className="p2a-xs font-medium p2a-muted">Completion ({routingLabel})</span>
            <span className="font-mono text-sm font-bold p2a-txt">{successPct}%</span>
          </div>
          <div className="mt-2 h-2 w-full overflow-hidden rounded-full bg-slate-700/40">
            <div
              className="h-full rounded-full transition-all"
              style={{
                width: `${Math.max(2, Math.min(100, successPct))}%`,
                backgroundColor: successPct >= 95 ? "#10b981" : successPct >= 80 ? "#f59e0b" : "#ef4444"
              }}
            />
          </div>
          <div className="mt-1.5 font-mono p2a-xs p2a-muted">
            <span className="p2a-tok">{fmtCount(completed)} branch ok</span> ·{" "}
            <span className={errorsTotal > 0 ? "p2a-tdanger" : ""}>{fmtCount(errorsTotal)} err</span>
            {initialRequests > 0 ? ` · ${fmtCount(initialRequests)} initial` : ""}
            {fanOutFactor > 0 ? ` (${fanOutFactor}× fan-out)` : ""}
          </div>
          {typeof uniqueOk === "number" && initialRequests > 0 ? (
            <div className="mt-0.5 font-mono p2a-xs p2a-muted">
              Unique requests completed: {fmtCount(uniqueOk)} / {fmtCount(initialRequests)}
            </div>
          ) : null}
        </div>
        <div className="p2a-card rounded-xl border p-3.5">
          <div className="flex items-center justify-between gap-2">
            <span className="p2a-xs font-medium p2a-muted">Events Processed</span>
            {run.metrics.limit_hit ? (
              <span className="p2a-btn-accent rounded border px-1.5 py-0.5 p2a-xs font-semibold">Cap reached</span>
            ) : null}
          </div>
          <div className="mt-1 font-mono text-xl font-bold p2a-txt">{fmtCount(run.metrics.events_processed ?? 0)}</div>
          <div className="mt-1 flex flex-wrap gap-x-3 gap-y-0.5 font-mono p2a-xs p2a-muted">
            <span>RPS: {run.metrics.effective_rps ?? 1000}</span>
            <span>Throttles: {fmtCount(run.metrics.throttles ?? 0)}</span>
            <span>Queue drops: {fmtCount(run.metrics.queue_drops ?? 0)}</span>
            <span>Cache hits: {fmtCount(run.metrics.cache_hits ?? 0)}</span>
            {(run.metrics.control_edges_skipped ?? 0) > 0 ? (
              <span>Ctrl skipped: {fmtCount(run.metrics.control_edges_skipped ?? 0)}</span>
            ) : null}
          </div>
        </div>
      </div>

      {/* Bottleneck Banner */}
      {bottlenecks.length > 0 ? (
        <div
          className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-red-500/35 bg-red-500/10 px-4 py-3"
          data-testid="simulation-bottleneck-banner"
        >
          <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
            <IcoAlert className="h-4 w-4 shrink-0 p2a-terr" />
            <span className="p2a-sm font-semibold p2a-txt">Bottleneck Nodes:</span>
            <div className="flex flex-wrap gap-1.5">
              {bottlenecks.map((id) => {
                const lbl = labelFor(id);
                const reason = reasonMap.get(id);
                return (
                  <button
                    key={id}
                    type="button"
                    data-testid={`sim-bottleneck-chip-${id}`}
                    title={reason ?? "Click to highlight this node on Canvas"}
                    onClick={() => onHighlightOne(id)}
                    className="p2a-badge-danger inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 p2a-xs font-semibold"
                  >
                    <span>{lbl}</span>
                    {reason ? <span className="font-normal opacity-85">— {reason}</span> : null}
                  </button>
                );
              })}
            </div>
          </div>
          <button
            type="button"
            data-testid="simulation-highlight-canvas-btn"
            onClick={onToggleHighlightAll}
            className="shrink-0 rounded-md bg-red-600 px-3 py-1.5 font-semibold text-white hover:bg-red-700"
          >
            {highlightedBottlenecks.size > 0 ? "Clear Highlights" : "Highlight on Canvas"}
          </button>
        </div>
      ) : (
        <div className="p2a-badge-success flex items-center gap-2 rounded-xl border px-4 py-2.5 p2a-sm" data-testid="simulation-healthy-banner">
          <IcoCheck className="h-4 w-4" />
          <span className="font-semibold">No bottleneck nodes detected</span>
          <span className="opacity-85">— all nodes stayed within normal latency, queue, and error bounds.</span>
        </div>
      )}

      {/* Side-by-side: Node Breakdown + Sampled Traces */}
      <div className="grid grid-cols-1 gap-4 xl:grid-cols-12">
        <div className="p2a-card flex flex-col rounded-xl border p-4 xl:col-span-7">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="font-semibold p2a-txt">Node Breakdown ({nodeRows.length})</div>
              <div className="p2a-xs p2a-muted">
                {engineStats?.length ? "Full-run per-node stats from engine (all visits, throttles, queue waits)" : "Aggregated from sampled trace window"}
              </div>
            </div>
            <label className="flex items-center gap-1.5 p2a-xs p2a-sub">
              Sort:
              <select
                aria-label="Sort node breakdown"
                data-testid="sim-node-sort"
                value={sortMode}
                onChange={(e) => setSortMode(e.target.value as SortMode)}
                className="p2a-ctl rounded border font-mono"
              >
                <option value="bottleneck">Bottleneck score</option>
                <option value="p95">Highest p95</option>
                <option value="visits">Most visits</option>
                <option value="pressure">Most throttles/errors</option>
              </select>
            </label>
          </div>

          {nodeRows.length > 0 ? (
            <div className="max-h-[440px] overflow-auto rounded-lg border p2a-bdr">
              <table data-testid="simulation-node-stats-table" className="w-full text-left p2a-xs">
                <thead className="sticky top-0 z-10 border-b p2a-bdr p2a-bg-s p2a-sub">
                  <tr>
                    <th className="py-2 pr-2 pl-3">Node</th>
                    <th className="px-2 text-right">Visits</th>
                    <th className="px-2 text-right">p50</th>
                    <th className="px-2 text-right">p95</th>
                    <th className="px-2 text-right">Throttles / Errors</th>
                    <th className="py-2 pr-3 pl-2">Status</th>
                  </tr>
                </thead>
                <tbody>
                  {nodeRows.map((r) => (
                    <tr key={r.node_id} className="border-t p2a-bdr-s p2a-hov">
                      <td className="py-2 pr-2 pl-3">
                        <div className="flex items-center justify-between gap-2">
                          <button
                            type="button"
                            title="Highlight on Canvas"
                            onClick={() => onHighlightOne(r.node_id)}
                            className="min-w-0 text-left"
                          >
                            <div className="truncate font-semibold p2a-txt">{labelFor(r.node_id)}</div>
                            <div className="truncate font-mono p2a-xs p2a-muted">
                              {labelFor(r.node_id) !== r.node_id ? r.node_id : `id: ${r.node_id}`}
                            </div>
                          </button>
                          {onTuneNode ? (
                            <button
                              type="button"
                              data-testid={`sim-tune-node-${r.node_id}`}
                              title="Open in What-If panel"
                              onClick={() => onTuneNode(r.node_id)}
                              className="p2a-cbtn shrink-0 p2a-xs"
                            >
                              Tune
                            </button>
                          ) : null}
                        </div>
                        {r.bottleneck_reason ? (
                          <div className="mt-0.5 font-sans p2a-xs p2a-tdanger">{r.bottleneck_reason}</div>
                        ) : null}
                      </td>
                      <td className="px-2 text-right font-mono p2a-txt">{fmtCount(r.visits)}</td>
                      <td className="px-2 text-right font-mono p2a-txt">
                        {r.visits === 0 ? "—" : fmtLatency(r.p50_latency_ms)}
                      </td>
                      <td className="px-2 text-right font-mono p2a-txt">
                        {r.visits === 0 ? (
                          "—"
                        ) : (
                          <div className="flex flex-col items-end gap-0.5">
                            <span>{fmtLatency(r.p95_latency_ms)}</span>
                            <div className="h-1 w-16 overflow-hidden rounded-full bg-slate-700/40">
                              <div
                                className={`h-full rounded-full ${r.is_bottleneck ? "bg-red-400" : "bg-emerald-400"}`}
                                style={{ width: `${Math.max(6, Math.round((r.p95_latency_ms / maxP95) * 100))}%` }}
                              />
                            </div>
                          </div>
                        )}
                      </td>
                      <td className="px-2 text-right font-mono">
                        <div className="flex flex-col items-end gap-0.5">
                          <span>
                            <span className={r.throttles > 0 ? "p2a-tdanger font-semibold" : "p2a-muted"}>
                              {fmtCount(r.throttles)} thr
                            </span>{" "}
                            /{" "}
                            <span className={r.errors > 0 ? "p2a-tdanger font-semibold" : "p2a-muted"}>
                              {fmtCount(r.errors)} err
                            </span>
                          </span>
                          {r.queue_drops > 0 || r.max_queue_depth > 0 ? (
                            <span className="p2a-xs p2a-muted">
                              drops:{fmtCount(r.queue_drops)} · maxQ:{fmtCount(r.max_queue_depth)}
                            </span>
                          ) : null}
                        </div>
                      </td>
                      <td className="py-2 pr-3 pl-2">
                        {r.is_bottleneck ? (
                          <span className="p2a-badge-danger rounded px-2 py-0.5 font-semibold">Bottleneck</span>
                        ) : (
                          <span className="p2a-badge-success rounded px-2 py-0.5 font-semibold">Healthy</span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="rounded-lg border border-dashed p2a-bdr p-6 text-center p2a-xs p2a-muted">
              No node traffic recorded in this run.
            </div>
          )}
        </div>

        <div className="p2a-card flex flex-col rounded-xl border p-4 xl:col-span-5">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="font-semibold p2a-txt">
                Sampled Traces ({filteredTraces.length} / {run.traces.length})
              </div>
              <div className="truncate font-mono p2a-xs p2a-muted" title={run.run_id}>
                run_id: {run.run_id}
              </div>
            </div>
            <div className="inline-flex rounded-md border p2a-bdr p2a-bg-s p-0.5 p2a-xs" role="group" aria-label="Trace outcome filter">
              {(["all", "errors", "ok"] as const).map((f) => {
                const cnt = traceCounts[f];
                const active = traceFilter === f;
                return (
                  <button
                    key={f}
                    type="button"
                    data-testid={`sim-trace-filter-${f}`}
                    aria-pressed={active}
                    onClick={() => setTraceFilter(f)}
                    className={`rounded px-2 py-0.5 font-semibold uppercase ${active ? "p2a-navy" : "p2a-sub"}`}
                  >
                    {f} ({cnt})
                  </button>
                );
              })}
            </div>
          </div>

          {filteredTraces.length > 0 ? (
            <div className="max-h-[440px] overflow-auto rounded-lg border p2a-bdr">
              <table data-testid="simulation-traces-table" className="w-full text-left font-mono p2a-xs">
                <thead className="sticky top-0 z-10 border-b p2a-bdr p2a-bg-s p2a-sub">
                  <tr>
                    <th className="py-2 pr-2 pl-3">Req</th>
                    <th className="px-2">Hop</th>
                    <th className="px-2">Node</th>
                    <th className="px-2">Outcome</th>
                    <th className="py-2 pr-3 pl-2 text-right">Latency</th>
                  </tr>
                </thead>
                <tbody>
                  {filteredTraces.slice(0, 50).map((t, i) => {
                    const nodeId = t.node_id ?? "-";
                    const outcome = t.outcome ?? "ok";
                    return (
                      <tr key={i} className="border-t p2a-bdr-s p2a-hov">
                        <td className="py-1.5 pr-2 pl-3 text-right">{t.request_id ?? i}</td>
                        <td className="px-2 text-center">{t.hop ?? 0}</td>
                        <td className="max-w-[140px] truncate px-2" title={nodeId}>
                          {labelFor(nodeId)}
                        </td>
                        <td className="px-2">
                          <span className={`inline-block rounded border px-1.5 py-0.5 font-semibold ${outcomeTone(outcome)}`}>
                            {outcome}
                          </span>
                        </td>
                        <td className="py-1.5 pr-3 pl-2 text-right">{fmtLatency(t.latency_ms ?? 0)}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          ) : (
            <div className="rounded-lg border border-dashed p2a-bdr p-6 text-center p2a-xs p2a-muted">
              No traces match the selected filter.
            </div>
          )}
          {filteredTraces.length > 50 ? (
            <div className="mt-1.5 text-right p2a-xs p2a-muted">
              Showing first 50 rows · use <strong>Export Run JSON</strong> for full data.
            </div>
          ) : null}
        </div>
      </div>
    </div>
  );
};
