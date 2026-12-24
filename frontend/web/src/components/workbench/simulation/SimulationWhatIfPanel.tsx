import React, { useEffect, useMemo, useState } from "react";

import type { SimulationNodeOverride } from "../../../api/types";
import { IcoAlert, IcoPulse, IcoRefresh } from "../../SvgIcon";
import { SimulationNumberInput } from "./SimulationNumberInput";

export interface SimulationNodeOption {
  id: string;
  label: string;
}

export interface SimulationWhatIfPanelProps {
  nodes: ReadonlyArray<SimulationNodeOption>;
  overrides: Record<string, SimulationNodeOverride>;
  baselineProfiles: Record<string, SimulationNodeOverride>;
  busy: boolean;
  initialSelectedNodeId?: string | null;
  selectionNonce?: number;
  onChangeOverrides: (next: Record<string, SimulationNodeOverride>) => void;
  onApplyAndRun: () => void;
}

function defaultOverrideFor(nodeId: string, overrides: Record<string, SimulationNodeOverride>): SimulationNodeOverride {
  return overrides[nodeId] ?? {};
}

export const SimulationWhatIfPanel: React.FC<SimulationWhatIfPanelProps> = ({
  nodes,
  overrides,
  baselineProfiles,
  busy,
  initialSelectedNodeId,
  selectionNonce,
  onChangeOverrides,
  onApplyAndRun
}) => {
  const [selectedNodeId, setSelectedNodeId] = useState<string>(
    initialSelectedNodeId || nodes[0]?.id || ""
  );

  useEffect(() => {
    if (initialSelectedNodeId) {
      setSelectedNodeId(initialSelectedNodeId);
    }
  }, [initialSelectedNodeId, selectionNonce]);

  const effectiveNodeId = nodes.some((n) => n.id === selectedNodeId)
    ? selectedNodeId
    : (nodes[0]?.id ?? "");

  const activeIds = useMemo(() => Object.keys(overrides), [overrides]);
  const current = defaultOverrideFor(effectiveNodeId, overrides);
  const base = baselineProfiles[effectiveNodeId] ?? {};

  const patchNode = (patch: Partial<SimulationNodeOverride> | null) => {
    if (!effectiveNodeId) return;
    const next = { ...overrides };
    if (patch === null) {
      delete next[effectiveNodeId];
    } else {
      const merged: SimulationNodeOverride = { ...(next[effectiveNodeId] ?? {}) };
      for (const [key, val] of Object.entries(patch)) {
        if (val === undefined || (typeof val === "number" && Number.isNaN(val))) {
          delete (merged as Record<string, unknown>)[key];
        } else {
          (merged as Record<string, unknown>)[key] = val;
        }
      }
      if (Object.keys(merged).length === 0) {
        delete next[effectiveNodeId];
      } else {
        next[effectiveNodeId] = merged;
      }
    }
    onChangeOverrides(next);
  };

  const removeOverride = (nodeId: string) => {
    const next = { ...overrides };
    delete next[nodeId];
    onChangeOverrides(next);
  };

  return (
    <div
      className="p2a-card mb-4 rounded-xl border p-4"
      data-testid="simulation-whatif-panel"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr pb-2.5">
        <div>
          <div className="flex items-center gap-2 font-semibold p2a-txt">
            <IcoPulse className="h-4 w-4 p2a-aws" /> What-If &amp; Fault Injection (Read-Only)
          </div>
          <p className="p2a-xs p2a-muted">
            Override latency, concurrency, failure rate, or cache hit for any node without editing the diagram.
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {activeIds.length > 0 ? (
            <button
              type="button"
              data-testid="sim-whatif-clear-all"
              disabled={busy}
              onClick={() => onChangeOverrides({})}
              className="p2a-cbtn"
            >
              <IcoRefresh className="h-3.5 w-3.5" /> Clear All ({activeIds.length})
            </button>
          ) : null}
          <button
            type="button"
            data-testid="sim-whatif-apply-btn"
            disabled={busy || !effectiveNodeId}
            onClick={onApplyAndRun}
            className="p2a-btn-amber inline-flex items-center gap-1.5 rounded-md px-3 py-1.5 font-semibold"
          >
            <IcoPulse className="h-3.5 w-3.5" /> Apply &amp; Re-run Simulation
          </button>
        </div>
      </div>

      <div className="mt-3 grid grid-cols-1 gap-3 lg:grid-cols-3">
        <div className="flex flex-col gap-2">
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Target Node
            <select
              aria-label="What-If Target Node"
              data-testid="sim-whatif-node-select"
              value={effectiveNodeId}
              onChange={(e) => setSelectedNodeId(e.target.value)}
              className="p2a-ctl rounded border font-mono"
            >
              {nodes.map((n) => (
                <option key={n.id} value={n.id}>
                  {n.label}
                  {n.label !== n.id ? ` (${n.id})` : ""}
                </option>
              ))}
            </select>
          </label>

          <div className="flex flex-wrap gap-1.5">
            <button
              type="button"
              data-testid="sim-preset-fault20"
              onClick={() => patchNode({ failure_rate_pct: 20 })}
              className="p2a-cbtn p2a-danger"
            >
              Inject 20% Fault
            </button>
            <button
              type="button"
              data-testid="sim-preset-slow250"
              onClick={() => patchNode({ latency_ms: (base.latency_ms ?? 12) + 250 })}
              className="p2a-cbtn"
            >
              Slow (+250 ms)
            </button>
            <button
              type="button"
              data-testid="sim-preset-conc2x"
              onClick={() =>
                patchNode({ concurrency_limit: Math.max(2, (base.concurrency_limit ?? 10) * 2) })
              }
              className="p2a-cbtn"
            >
              2× Concurrency
            </button>
            <button
              type="button"
              data-testid="sim-preset-cache80"
              onClick={() => patchNode({ cache_hit_rate_pct: 80 })}
              className="p2a-cbtn"
            >
              80% Cache Hit
            </button>
            <button
              type="button"
              data-testid="sim-preset-reset-node"
              onClick={() => patchNode(null)}
              className="p2a-cbtn"
            >
              Reset Node
            </button>
          </div>
        </div>

        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 lg:col-span-2">
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Latency (ms)
            <SimulationNumberInput
              ariaLabel="What-If Latency ms"
              testId="sim-whatif-latency"
              allowDecimal
              min={0.1}
              max={60000}
              placeholder={String(base.latency_ms ?? "auto")}
              value={current.latency_ms}
              onChange={(v) => patchNode({ latency_ms: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Concurrency Limit
            <SimulationNumberInput
              ariaLabel="What-If Concurrency Limit"
              testId="sim-whatif-concurrency"
              allowDecimal={false}
              min={1}
              max={100000}
              placeholder={String(base.concurrency_limit ?? "auto")}
              value={current.concurrency_limit}
              onChange={(v) => patchNode({ concurrency_limit: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Max RPS
            <SimulationNumberInput
              ariaLabel="What-If Max RPS"
              testId="sim-whatif-rps"
              allowDecimal
              min={1}
              max={1000000}
              placeholder={String(base.requests_per_second ?? "auto")}
              value={current.requests_per_second}
              onChange={(v) => patchNode({ requests_per_second: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Failure Rate (%)
            <SimulationNumberInput
              ariaLabel="What-If Failure Rate %"
              testId="sim-whatif-failure"
              allowDecimal
              min={0}
              max={100}
              placeholder={String(base.failure_rate_pct ?? "0")}
              value={current.failure_rate_pct}
              onChange={(v) => patchNode({ failure_rate_pct: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Cache Hit (%)
            <SimulationNumberInput
              ariaLabel="What-If Cache Hit %"
              testId="sim-whatif-cache"
              allowDecimal
              min={0}
              max={100}
              placeholder={String(base.cache_hit_rate_pct ?? "0")}
              value={current.cache_hit_rate_pct}
              onChange={(v) => patchNode({ cache_hit_rate_pct: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Queue Max Depth
            <SimulationNumberInput
              ariaLabel="What-If Queue Max Depth"
              testId="sim-whatif-queue"
              allowDecimal={false}
              min={1}
              max={100000}
              placeholder={String(base.queue_max_depth ?? "auto")}
              value={current.queue_max_depth}
              onChange={(v) => patchNode({ queue_max_depth: v })}
              className="p2a-input rounded border px-2 py-1 font-mono"
            />
          </label>
          <label className="col-span-full flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Cold Start (+120 ms on first 2 visits)
            <select
              aria-label="What-If Cold Start"
              data-testid="sim-whatif-cold-start"
              value={
                current.cold_start_enabled === true
                  ? "on"
                  : current.cold_start_enabled === false
                    ? "off"
                    : "auto"
              }
              onChange={(e) => {
                const v = e.target.value;
                patchNode({
                  cold_start_enabled: v === "on" ? true : v === "off" ? false : undefined
                });
              }}
              className="p2a-ctl rounded border font-mono"
            >
              <option value="auto">Auto ({base.cold_start_enabled ? "On" : "Off"})</option>
              <option value="on">Force On (+120 ms cold start)</option>
              <option value="off">Force Off (Provisioned)</option>
            </select>
          </label>
        </div>
      </div>

      {activeIds.length > 0 ? (
        <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t p2a-bdr pt-2.5 p2a-xs">
          <span className="inline-flex items-center gap-1 font-semibold p2a-twarn">
            <IcoAlert className="h-3.5 w-3.5" /> Active overrides ({activeIds.length}):
          </span>
          {activeIds.map((id) => {
            const ov = overrides[id];
            const lbl = nodes.find((n) => n.id === id)?.label ?? id;
            const summary = Object.entries(ov)
              .filter(([, v]) => v !== undefined)
              .map(([k, v]) => `${k}=${v}`)
              .join(", ");
            return (
              <span
                key={id}
                className="inline-flex items-center gap-1.5 rounded-full border p2a-bdr p2a-bg-s px-2.5 py-0.5"
              >
                <span className="font-semibold p2a-txt">{lbl}</span>
                <span className="font-mono p2a-muted">({summary})</span>
                <button
                  type="button"
                  aria-label={`Remove override for ${id}`}
                  onClick={() => removeOverride(id)}
                  className="font-bold p2a-tdanger"
                >
                  ×
                </button>
              </span>
            );
          })}
        </div>
      ) : null}
    </div>
  );
};
