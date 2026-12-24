import React, { useEffect, useMemo, useState } from "react";

import type { WorkbenchApiPort } from "../../../api/client";
import type {
  ArchitectureDocument,
  SimulationNodeOverride,
  SimulationRoutingMode,
  SimulationRun
} from "../../../api/types";
import { IcoPulse } from "../../SvgIcon";
import { EmptyWorkbenchNotice, useWorkbenchTask, WorkbenchError } from "../WorkbenchShared";
import { SimulationControlsCard } from "./SimulationControlsCard";
import { SimulationResultsGrid } from "./SimulationResultsGrid";
import { SimulationWhatIfPanel } from "./SimulationWhatIfPanel";

export interface SimulationViewProps {
  api: WorkbenchApiPort;
  docId: string;
  docRevision?: number;
  document?: ArchitectureDocument | null;
  activePageId?: string;
  cachedRun?: { key: string; run: SimulationRun } | null;
  onCacheRun?: (entry: { key: string; run: SimulationRun }) => void;
  highlightedBottlenecks: ReadonlySet<string>;
  onHighlightBottlenecks: (nodeIds: string[]) => void;
  onJumpToCanvas: () => void;
}

interface DocSimState {
  seed: number;
  requests: number;
  maxEvents: number;
  targetRps: number | null;
  burstMultiplier: number;
  routingMode: SimulationRoutingMode;
  includeControlFlow: boolean;
  pageId: string;
  overrides: Record<string, SimulationNodeOverride>;
}

const DEFAULT_SIM_STATE = (pageId: string): DocSimState => ({
  seed: 42,
  requests: 250,
  maxEvents: 50000,
  targetRps: null,
  burstMultiplier: 1,
  routingMode: "fan_out",
  includeControlFlow: false,
  pageId,
  overrides: {}
});

export const SimulationWorkbenchView: React.FC<SimulationViewProps> = ({
  api,
  docId,
  docRevision = 0,
  document,
  activePageId,
  cachedRun,
  onCacheRun,
  highlightedBottlenecks,
  onHighlightBottlenecks,
  onJumpToCanvas
}) => {
  const { busy: running, error, setError, run: runTask } = useWorkbenchTask();

  const pages = document?.pages ?? [];
  const defaultPageId = activePageId || pages[0]?.id || "";

  const [docState, setDocState] = useState<{ docId: string; value: DocSimState }>({
    docId,
    value: DEFAULT_SIM_STATE(defaultPageId)
  });
  const state = docState.docId === docId ? docState.value : DEFAULT_SIM_STATE(defaultPageId);
  const effectivePageId =
    state.pageId && pages.some((p) => p.id === state.pageId) ? state.pageId : defaultPageId;
  const cacheKey = `${docId}:${docRevision}:${effectivePageId}`;
  const [localRun, setLocalRun] = useState<{ key: string; run: SimulationRun } | null>(null);
  const run =
    localRun?.key === cacheKey
      ? localRun.run
      : cachedRun?.key === cacheKey
        ? cachedRun.run
        : null;
  const scopeKey = `${docId}:${effectivePageId}`;
  const patchState = (patch: Partial<DocSimState>) =>
    setDocState({ docId, value: { ...state, ...patch } });

  const [whatIfState, setWhatIfState] = useState<{
    scope: string;
    open: boolean;
    tuneNodeId: string | null;
    tuneSeq: number;
  }>({ scope: scopeKey, open: false, tuneNodeId: null, tuneSeq: 0 });
  const whatIfOpen = whatIfState.scope === scopeKey ? whatIfState.open : false;
  const tuneNodeId = whatIfState.scope === scopeKey ? whatIfState.tuneNodeId : null;
  const tuneSeq = whatIfState.scope === scopeKey ? whatIfState.tuneSeq : 0;

  useEffect(() => {
    setError(null);
  }, [docId, effectivePageId, setError]);

  const nodeMetaMap = useMemo(() => {
    const map = new Map<string, { label: string; slug?: string }>();
    const ordered =
      !effectivePageId
        ? pages
        : [...pages.filter((p) => p.id === effectivePageId), ...pages.filter((p) => p.id !== effectivePageId)];
    for (const page of ordered) {
      for (const n of page.topology?.nodes ?? []) {
        map.set(n.id, { label: n.label || n.id, slug: n.catalog_ref?.slug });
      }
    }
    return map;
  }, [pages, effectivePageId]);

  const labelFor = (nodeId: string) => nodeMetaMap.get(nodeId)?.label ?? nodeId;

  const pageNodes = useMemo(() => {
    const page = pages.find((p) => p.id === effectivePageId) ?? pages[0];
    return (page?.topology?.nodes ?? []).map((n) => ({ id: n.id, label: n.label || n.id }));
  }, [pages, effectivePageId]);

  const resolvedBaselines = useMemo<Record<string, SimulationNodeOverride>>(() => {
    return (run?.metrics.resolved_node_profiles as Record<string, SimulationNodeOverride> | undefined) ?? {};
  }, [run]);

  const bottlenecks = useMemo(() => run?.metrics.bottleneck_node_ids ?? [], [run]);
  const overrideCount = Object.keys(state.overrides).length;

  if (!docId) return <EmptyWorkbenchNotice title="Bounded Discrete-Event Simulation" />;

  const executeSimulation = (overrideState?: DocSimState) =>
    runTask(async () => {
      const s = overrideState ?? state;
      const targetPageId =
        s.pageId && pages.some((p) => p.id === s.pageId) ? s.pageId : defaultPageId;
      const runKey = `${docId}:${docRevision}:${targetPageId}`;
      const res = await api.runSimulation(docId, {
        ...(targetPageId ? { page_id: targetPageId } : {}),
        seed: s.seed,
        initial_requests: s.requests,
        max_events: s.maxEvents,
        ...(s.targetRps !== null ? { target_rps: s.targetRps } : {}),
        ...(s.burstMultiplier > 1 ? { burst_multiplier: s.burstMultiplier } : {}),
        include_control_flow: s.includeControlFlow,
        routing_mode: s.routingMode,
        ...(Object.keys(s.overrides).length > 0 ? { node_overrides: s.overrides } : {})
      });
      setLocalRun({ key: runKey, run: res });
      onCacheRun?.({ key: runKey, run: res });
    });

  const toggleHighlightAll = () => {
    if (highlightedBottlenecks.size > 0) {
      onHighlightBottlenecks([]);
    } else {
      onHighlightBottlenecks(bottlenecks);
      onJumpToCanvas();
    }
  };

  const handleHighlightOne = (nodeId: string) => {
    onHighlightBottlenecks([nodeId]);
    onJumpToCanvas();
  };

  const handleOpenTune = (nodeId: string) => {
    setWhatIfState((prev) => ({
      scope: scopeKey,
      open: true,
      tuneNodeId: nodeId,
      tuneSeq: prev.scope === scopeKey ? prev.tuneSeq + 1 : 1
    }));
  };

  return (
    <div className="p2a-view" data-testid="simulation-workbench">
      <SimulationControlsCard
        docId={docId}
        runJsonData={run}
        running={running}
        seed={state.seed}
        requests={state.requests}
        maxEvents={state.maxEvents}
        targetRps={state.targetRps}
        burstMultiplier={state.burstMultiplier}
        routingMode={state.routingMode}
        includeControlFlow={state.includeControlFlow}
        pages={pages.map((p) => ({ id: p.id, name: p.name || p.id }))}
        selectedPageId={effectivePageId}
        onSelectPageId={(pageId) => {
          patchState({ pageId, overrides: {} });
          setError(null);
        }}
        onSeedChange={(seed) => patchState({ seed })}
        onRequestsChange={(requests) => patchState({ requests })}
        onMaxEventsChange={(maxEvents) => patchState({ maxEvents })}
        onTargetRpsChange={(targetRps) => patchState({ targetRps })}
        onBurstChange={(burstMultiplier) => patchState({ burstMultiplier })}
        onRoutingModeChange={(routingMode) => patchState({ routingMode })}
        onIncludeControlFlowChange={(includeControlFlow) => patchState({ includeControlFlow })}
        whatIfOpen={whatIfOpen}
        activeOverrideCount={overrideCount}
        onToggleWhatIf={() =>
          setWhatIfState((prev) => ({
            scope: scopeKey,
            open: prev.scope === scopeKey ? !prev.open : true,
            tuneNodeId: prev.scope === scopeKey ? prev.tuneNodeId : null,
            tuneSeq: prev.scope === scopeKey ? prev.tuneSeq : 0
          }))
        }
        onRun={() => void executeSimulation()}
      />

      {whatIfOpen ? (
        <SimulationWhatIfPanel
          nodes={pageNodes}
          overrides={state.overrides}
          baselineProfiles={resolvedBaselines}
          busy={running}
          initialSelectedNodeId={tuneNodeId}
          selectionNonce={tuneSeq}
          onChangeOverrides={(overrides) => patchState({ overrides })}
          onApplyAndRun={() => {
            const next = { ...state };
            void executeSimulation(next);
          }}
        />
      ) : null}

      {error ? <WorkbenchError message={error} onDismiss={() => setError(null)} /> : null}

      {run ? (
        <SimulationResultsGrid
          run={run}
          labelFor={labelFor}
          highlightedBottlenecks={highlightedBottlenecks}
          onToggleHighlightAll={toggleHighlightAll}
          onHighlightOne={handleHighlightOne}
          onTuneNode={handleOpenTune}
        />
      ) : (
        <div className="p2a-card rounded-xl border border-dashed p-8 text-center">
          <div className="mx-auto mb-3 flex h-11 w-11 items-center justify-center rounded-full border p2a-bdr p2a-bg-s">
            <IcoPulse className="h-5 w-5 p2a-aws" />
          </div>
          <h4 className="text-sm font-bold p2a-txt">Quick Start: Measure Latency &amp; Bottlenecks</h4>
          <p className="mx-auto mt-1.5 max-w-xl p2a-xs p2a-muted">
            Pick a workload preset, tune Target RPS / Burst / Routing above (or open <strong>What-If &amp; Faults</strong> to inject latency or errors), then click <strong>Run Bounded Simulation</strong>.
          </p>
        </div>
      )}
    </div>
  );
};

export default SimulationWorkbenchView;
