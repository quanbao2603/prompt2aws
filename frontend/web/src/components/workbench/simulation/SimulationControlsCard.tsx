import React from "react";

import type { SimulationRoutingMode } from "../../../api/types";
import { IcoLoader, IcoPulse, IcoSliders, IcoSparkles } from "../../SvgIcon";
import { SimulationNumberInput } from "./SimulationNumberInput";
import { JsonDownloadBtn } from "../WorkbenchShared";

export interface SimulationPreset {
  label: string;
  requests: number;
  hint: string;
}

export const SIMULATION_PRESETS: ReadonlyArray<SimulationPreset> = [
  { label: "Light", requests: 100, hint: "Smoke check" },
  { label: "Standard", requests: 250, hint: "Balanced load" },
  { label: "Peak", requests: 1000, hint: "Black Friday" },
  { label: "Stress", requests: 2500, hint: "Limit test" }
];

export interface SimulationControlsCardProps {
  docId: string;
  runJsonData: unknown | null;
  running: boolean;
  seed: number;
  requests: number;
  maxEvents: number;
  targetRps: number | null;
  burstMultiplier: number;
  routingMode: SimulationRoutingMode;
  includeControlFlow: boolean;
  pages: ReadonlyArray<{ id: string; name: string }>;
  selectedPageId: string;
  onSelectPageId: (pageId: string) => void;
  onSeedChange: (v: number) => void;
  onRequestsChange: (v: number) => void;
  onMaxEventsChange: (v: number) => void;
  onTargetRpsChange: (v: number | null) => void;
  onBurstChange: (v: number) => void;
  onRoutingModeChange: (mode: SimulationRoutingMode) => void;
  onIncludeControlFlowChange: (v: boolean) => void;
  whatIfOpen: boolean;
  activeOverrideCount: number;
  onToggleWhatIf: () => void;
  onRun: () => void;
}

export const SimulationControlsCard: React.FC<SimulationControlsCardProps> = ({
  docId,
  runJsonData,
  running,
  seed,
  requests,
  maxEvents,
  targetRps,
  burstMultiplier,
  routingMode,
  includeControlFlow,
  pages,
  selectedPageId,
  onSelectPageId,
  onSeedChange,
  onRequestsChange,
  onMaxEventsChange,
  onTargetRpsChange,
  onBurstChange,
  onRoutingModeChange,
  onIncludeControlFlowChange,
  whatIfOpen,
  activeOverrideCount,
  onToggleWhatIf,
  onRun
}) => {
  return (
    <div className="p2a-card mb-4 rounded-xl border p-4">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b p2a-bdr pb-3">
        <div>
          <h3 className="flex items-center gap-2 text-base font-bold p2a-txt">
            <IcoPulse className="h-4 w-4 p2a-aws" /> Traffic &amp; Bottleneck Simulation
          </h3>
          <p className="p2a-xs p2a-muted">
            Offline deterministic discrete-event load test · read-only on diagram (never mutates topology)
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            data-testid="simulation-whatif-toggle"
            aria-expanded={whatIfOpen}
            onClick={onToggleWhatIf}
            className={`inline-flex items-center gap-1 rounded-lg border px-3 py-2 p2a-sm font-semibold ${
              activeOverrideCount > 0 || whatIfOpen ? "p2a-btn-amber" : "p2a-btn-card"
            }`}
          >
            <IcoSparkles className="h-3.5 w-3.5" /> What-If &amp; Faults
            {activeOverrideCount > 0 ? (
              <span className="rounded-full bg-slate-900/30 px-1.5 py-0.25 font-mono p2a-xs">
                {activeOverrideCount}
              </span>
            ) : null}
          </button>
          {runJsonData !== null ? (
            <JsonDownloadBtn
              filename={`${docId}.simulation.json`}
              data={runJsonData}
              label="Export Run JSON"
              className="p2a-btn-card"
            />
          ) : null}
          <button
            type="button"
            data-testid="simulation-run-btn"
            disabled={running}
            onClick={onRun}
            className="p2a-btn-amber inline-flex items-center gap-1.5 rounded-lg px-4 py-2 font-semibold"
          >
            {running ? <IcoLoader className="h-4 w-4 animate-spin" /> : <IcoPulse className="h-4 w-4" />}
            {running ? "Simulating..." : "Run Bounded Simulation"}
          </button>
        </div>
      </div>

      <div className="mt-3 flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-2" role="group" aria-label="Workload presets">
          <span className="inline-flex items-center gap-1 p2a-xs font-semibold p2a-sub">
            <IcoSliders className="h-3.5 w-3.5" /> Workload Load
          </span>
          {SIMULATION_PRESETS.map((preset) => {
            const active = requests === preset.requests;
            return (
              <button
                key={preset.label}
                type="button"
                data-testid={`sim-preset-${preset.requests}`}
                aria-pressed={active}
                title={preset.hint}
                onClick={() => onRequestsChange(preset.requests)}
                className={`rounded-full border px-3 py-1 p2a-xs font-semibold ${
                  active ? "p2a-btn-amber" : "p2a-btn-card"
                }`}
              >
                {preset.label} · {preset.requests.toLocaleString("en-US")}
              </button>
            );
          })}
        </div>

        <div className="flex flex-wrap items-end gap-2.5">
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Initial Requests
            <SimulationNumberInput
              ariaLabel="Initial Requests"
              testId="sim-input-requests"
              allowDecimal={false}
              min={1}
              max={50000}
              fallbackOnEmpty={100}
              value={requests}
              onChange={(v) => {
                if (v !== undefined) onRequestsChange(v);
              }}
              className="p2a-input w-24 rounded-md border px-2 py-1.5 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Target RPS
            <SimulationNumberInput
              ariaLabel="Target RPS"
              testId="sim-input-rps"
              allowDecimal
              min={1}
              max={1000000}
              placeholder="1000"
              value={targetRps}
              onChange={(v) => onTargetRpsChange(v ?? null)}
              className="p2a-input w-24 rounded-md border px-2 py-1.5 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Burst Spike
            <select
              aria-label="Burst Spike"
              data-testid="sim-input-burst"
              value={String(burstMultiplier)}
              onChange={(e) => onBurstChange(Number(e.target.value) || 1)}
              className="p2a-ctl rounded-md border font-mono"
            >
              <option value="1">1.0× (steady)</option>
              <option value="1.5">1.5×</option>
              <option value="2">2.0×</option>
              <option value="4">4.0×</option>
              <option value="8">8.0×</option>
            </select>
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Seed
            <SimulationNumberInput
              ariaLabel="Deterministic Seed"
              testId="sim-input-seed"
              allowDecimal={false}
              min={1}
              max={999999999}
              fallbackOnEmpty={1}
              value={seed}
              onChange={(v) => {
                if (v !== undefined) onSeedChange(v);
              }}
              className="p2a-input w-20 rounded-md border px-2 py-1.5 font-mono"
            />
          </label>
          <label className="flex flex-col gap-1 p2a-xs font-semibold p2a-sub">
            Max Events
            <SimulationNumberInput
              ariaLabel="Max Events Cap"
              testId="sim-input-max-events"
              allowDecimal={false}
              min={100}
              max={500000}
              fallbackOnEmpty={50000}
              value={maxEvents}
              onChange={(v) => {
                if (v !== undefined) onMaxEventsChange(v);
              }}
              className="p2a-input w-24 rounded-md border px-2 py-1.5 font-mono"
            />
          </label>
        </div>
      </div>

      <div className="mt-3 flex flex-wrap items-center justify-between gap-3 border-t p2a-bdr pt-2.5">
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-1.5 p2a-xs">
            <span className="font-semibold p2a-sub">Routing:</span>
            <div className="inline-flex rounded-md border p2a-bdr p2a-bg-s p-0.5" role="group" aria-label="Simulation routing mode">
              <button
                type="button"
                data-testid="sim-routing-fan_out"
                aria-pressed={routingMode === "fan_out"}
                onClick={() => onRoutingModeChange("fan_out")}
                title="Fan-out: a request traverses every outgoing data-flow branch"
                className={`rounded px-2 py-0.5 font-semibold ${
                  routingMode === "fan_out" ? "p2a-navy" : "p2a-sub"
                }`}
              >
                Fan-Out (all branches)
              </button>
              <button
                type="button"
                data-testid="sim-routing-single_path"
                aria-pressed={routingMode === "single_path"}
                onClick={() => onRoutingModeChange("single_path")}
                title="Single-Path: each request follows 1 branch at branching nodes"
                className={`rounded px-2 py-0.5 font-semibold ${
                  routingMode === "single_path" ? "p2a-navy" : "p2a-sub"
                }`}
              >
                Single-Path (1 branch)
              </button>
            </div>
          </div>
          <label className="inline-flex cursor-pointer items-center gap-1.5 p2a-xs font-semibold p2a-sub">
            <input
              type="checkbox"
              data-testid="sim-include-control-flow"
              checked={includeControlFlow}
              onChange={(e) => onIncludeControlFlowChange(e.target.checked)}
            />
            Include Observability / Auth control edges
          </label>
        </div>

        {pages.length > 1 ? (
          <label className="flex items-center gap-1.5 p2a-xs font-semibold p2a-sub">
            Page:
            <select
              aria-label="Simulation Page"
              data-testid="sim-page-select"
              value={selectedPageId}
              onChange={(e) => onSelectPageId(e.target.value)}
              className="p2a-ctl rounded border font-mono"
            >
              {pages.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name} ({p.id})
                </option>
              ))}
            </select>
          </label>
        ) : null}
      </div>
    </div>
  );
};
