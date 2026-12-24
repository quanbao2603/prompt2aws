import React from "react";

import type { MiniStackHybridResponse } from "../../api/types";

export interface MiniStackHybridResultsProps {
  hybrid: MiniStackHybridResponse;
}

export const MiniStackHybridResults: React.FC<MiniStackHybridResultsProps> = ({ hybrid }) => {
  const metrics = hybrid.simulation.metrics;
  return (
    <div
      data-testid="ministack-hybrid-result"
      className="space-y-2 rounded-xl border p2a-bdr p-3"
    >
      <div className="text-xs font-semibold">Hybrid Simulation Results</div>
      <div className="grid grid-cols-4 gap-2 text-center">
        <div className="p2a-bg-ch rounded-lg p-2">
          <div className="p2a-muted text-[10px]">p50</div>
          <div className="font-mono text-xs font-semibold">
            {(metrics?.p50_latency_ms ?? 0).toFixed(1)} ms
          </div>
        </div>
        <div className="p2a-bg-ch rounded-lg p-2">
          <div className="p2a-muted text-[10px]">p95</div>
          <div className="font-mono text-xs font-semibold">
            {(metrics?.p95_latency_ms ?? 0).toFixed(1)} ms
          </div>
        </div>
        <div className="p2a-bg-ch rounded-lg p-2">
          <div className="p2a-muted text-[10px]">Completed</div>
          <div className="font-mono text-xs font-semibold">
            {metrics?.completed_requests ?? 0}
          </div>
        </div>
        <div className="p2a-bg-ch rounded-lg p-2">
          <div className="p2a-muted text-[10px]">Errors</div>
          <div className="font-mono text-xs font-semibold p2a-terr">
            {metrics?.errors ?? 0}
          </div>
        </div>
      </div>
      {hybrid.probes.length > 0 ? (
        <div className="space-y-1">
          <div className="p2a-sub text-[11px] font-medium">Live Loopback Probes</div>
          {hybrid.probes.map((probe) => (
            <div
              key={probe.node_id}
              data-testid={`ministack-probe-${probe.node_id}`}
              className="flex items-center justify-between rounded-md border p2a-bdr px-2 py-1 text-[11px]"
            >
              <span className="truncate font-mono">{probe.node_id}</span>
              <span
                className={`ml-2 shrink-0 font-mono ${
                  probe.reachable ? "p2a-tok" : "p2a-terr"
                }`}
              >
                {probe.reachable
                  ? `${probe.latency_ms.toFixed(1)} ms`
                  : probe.error ?? "unreachable"}
              </span>
            </div>
          ))}
        </div>
      ) : null}
    </div>
  );
};
