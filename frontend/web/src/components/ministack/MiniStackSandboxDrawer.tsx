import React from "react";

import type { CanvasMinistackNodeBadge } from "../canvas/canvasContext";
import { IcoAlert, IcoPulse, IcoRefresh, IcoX } from "../SvgIcon";
import type { MiniStackConsoleTarget } from "./consoleSchemas";
import { MiniStackHybridResults } from "./MiniStackHybridResults";
import { MiniStackResourceList } from "./MiniStackResourceList";
import { useMiniStackSandbox, type MiniStackSandboxApi } from "./useMiniStackSandbox";

interface MiniStackSandboxDrawerProps {
  docId: string;
  activePageId: string;
  endpoint: string;
  region: string;
  api: MiniStackSandboxApi;
  onConfigChange: (endpoint: string, region: string) => void;
  onBadgesChange: (badges: ReadonlyMap<string, CanvasMinistackNodeBadge> | null) => void;
  onOpenConsole: (target: MiniStackConsoleTarget) => void;
  onClose: () => void;
}

export const MiniStackSandboxDrawer: React.FC<MiniStackSandboxDrawerProps> = ({
  docId,
  activePageId,
  endpoint,
  region,
  api,
  onConfigChange,
  onBadgesChange,
  onOpenConsole,
  onClose
}) => {
  const sb = useMiniStackSandbox(
    docId,
    activePageId,
    endpoint,
    region,
    api,
    onConfigChange,
    onBadgesChange
  );

  return (
    <aside
      aria-label="MiniStack Local Sandbox"
      data-testid="ministack-sandbox-drawer"
      className="p2a-drawer p2a-sh pointer-events-auto absolute top-3 right-3 bottom-3 z-30 flex w-[440px] max-w-[calc(100vw-80px)] flex-col overflow-hidden rounded-xl border"
    >
      <div className="p2a-bdr flex items-center justify-between border-b px-4 py-3">
        <div>
          <h2 className="flex items-center gap-2 text-sm font-semibold">
            <span>MiniStack Sandbox</span>
            <span className="p2a-badge-success rounded px-1.5 py-0.5 text-[10px] font-bold">
              LOCAL
            </span>
          </h2>
          <p className="p2a-muted text-[11px]">Local loopback sandbox &amp; interactive Mini-Consoles</p>
        </div>
        <button
          type="button"
          data-testid="ministack-close"
          aria-label="Close MiniStack Sandbox"
          onClick={onClose}
          className="p2a-hov rounded-lg p-1.5"
        >
          <IcoX className="h-4 w-4" />
        </button>
      </div>

      <div className="flex-1 space-y-3 overflow-auto p-3.5">
        <div className="p2a-badge-success rounded-lg border px-3 py-2 text-[11px] leading-relaxed">
          Local Loopback Sandbox (127.0.0.1 / localhost only). Never touches real AWS accounts.
        </div>

        <div className="space-y-2 rounded-xl border p2a-bdr p-3">
          <div className="grid grid-cols-3 gap-2">
            <label className="col-span-2 block">
              <span className="p2a-sub mb-1 block text-[11px]">Endpoint</span>
              <input
                type="text"
                data-testid="ministack-endpoint-input"
                value={sb.endpointDraft}
                onChange={(e) => sb.setEndpointDraft(e.target.value)}
                className="p2a-input w-full rounded-lg border px-2 py-1 font-mono text-xs"
              />
            </label>
            <label className="block">
              <span className="p2a-sub mb-1 block text-[11px]">Region</span>
              <input
                type="text"
                data-testid="ministack-region-input"
                value={sb.regionDraft}
                onChange={(e) => sb.setRegionDraft(e.target.value)}
                className="p2a-input w-full rounded-lg border px-2 py-1 font-mono text-xs"
              />
            </label>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              data-testid="ministack-test-conn"
              disabled={sb.busy !== null}
              onClick={() => void sb.handleTestConnection()}
              className="p2a-hov rounded-lg border px-2.5 py-1 text-xs font-medium"
            >
              {sb.busy === "test" ? "Testing..." : "Test Connection"}
            </button>
            {sb.health ? (
              <span
                data-testid="ministack-conn-status"
                className={`rounded-full border px-2 py-0.5 text-[11px] font-medium ${
                  sb.health.reachable ? "p2a-badge-success" : "p2a-badge-danger"
                }`}
              >
                {sb.health.reachable
                  ? `Reachable (${sb.health.latency_ms} ms)`
                  : `Unreachable — ${sb.health.message}`}
              </span>
            ) : null}
          </div>
          {sb.health && !sb.health.reachable ? (
            <div className="p2a-muted font-mono text-[11px]">
              Tip: docker run -p 4566:4566 nahuelnucera/ministack
            </div>
          ) : null}
        </div>

        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            data-testid="ministack-plan-refresh"
            disabled={sb.busy !== null}
            onClick={() => void sb.loadPlan()}
            className="p2a-hov flex items-center gap-1 rounded-lg border px-2.5 py-1.5 text-xs"
          >
            <IcoRefresh className="h-3.5 w-3.5" /> Plan
          </button>
          <button
            type="button"
            data-testid="ministack-deploy-all"
            disabled={sb.busy !== null || sb.supportedList.length === 0}
            onClick={() => void sb.handleDeployAll()}
            className="p2a-act rounded-lg bg-emerald-600 px-3 py-1.5 text-xs font-semibold text-white disabled:opacity-50"
          >
            {sb.busy === "deploy" ? "Deploying..." : "Deploy All"}
          </button>
          <button
            type="button"
            data-testid="ministack-teardown-all"
            disabled={sb.busy !== null}
            onClick={() => void sb.handleTeardownAll()}
            className="p2a-badge-danger rounded-lg border px-2.5 py-1.5 text-xs font-medium"
          >
            {sb.busy === "teardown" ? "Tearing down..." : "Teardown All"}
          </button>
          <button
            type="button"
            data-testid="ministack-hybrid-sim"
            disabled={sb.busy !== null}
            onClick={() => void sb.handleHybridSimulation()}
            className="p2a-hov flex items-center gap-1 rounded-lg border px-2.5 py-1.5 text-xs"
          >
            <IcoPulse className="h-3.5 w-3.5" />
            {sb.busy === "hybrid" ? "Simulating..." : "Hybrid Simulation"}
          </button>
        </div>

        {sb.error ? (
          <div role="alert" className="p2a-badge-danger flex items-center gap-1.5 rounded-lg border px-3 py-2 text-xs">
            <IcoAlert className="h-3.5 w-3.5 shrink-0" /> {sb.error}
          </div>
        ) : null}

        {sb.resLabel ? (
          <div data-testid="ministack-deploy-summary" className="p2a-muted text-xs">
            {sb.resLabel}
          </div>
        ) : null}

        <MiniStackResourceList
          supportedList={sb.supportedList}
          unsupportedList={sb.unsupportedList}
          outcomesByNode={sb.outcomesByNode}
          onOpenConsole={onOpenConsole}
        />

        {sb.hybrid ? <MiniStackHybridResults hybrid={sb.hybrid} /> : null}
      </div>
    </aside>
  );
};
