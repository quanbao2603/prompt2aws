import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";

import type { WorkbenchApiPort } from "../../../api/services/workbenchApi";
import type { ArchitectureDocument, ArchitecturePage, SimulationNodeOverride, SimulationRun, SimulationNodeStat } from "../../../api/types";
import type {
  CanvasEdgeTrafficMetric,
  CanvasPlaybackOverlayState
} from "../canvasContext";
import { IcoAlert, IcoPlay, IcoPulse, IcoRefresh } from "../../SvgIcon";

type PlaybackSpeed = 0.5 | 1 | 2;

interface CanvasPlaybackBarProps {
  open: boolean;
  api: Pick<WorkbenchApiPort, "runSimulation">;
  docId: string;
  activePageId?: string;
  document: ArchitectureDocument | null;
  onOverlayChange: (state: CanvasPlaybackOverlayState | null) => void;
  onClose: () => void;
}

function computeReachableNodes(
  page: ArchitecturePage,
  killedNodeIds: ReadonlySet<string>
): Set<string> {
  const nodeIds = new Set(page.topology.nodes.map((n) => n.id));
  const inDegree = new Map<string, number>();
  const outgoing = new Map<string, string[]>();
  for (const id of nodeIds) {
    inDegree.set(id, 0);
    outgoing.set(id, []);
  }
  for (const edge of page.topology.edges) {
    if (!nodeIds.has(edge.from) || !nodeIds.has(edge.to)) continue;
    inDegree.set(edge.to, (inDegree.get(edge.to) ?? 0) + 1);
    const list = outgoing.get(edge.from) ?? [];
    list.push(edge.to);
    outgoing.set(edge.from, list);
  }

  let roots = page.topology.nodes.map((n) => n.id).filter((id) => (inDegree.get(id) ?? 0) === 0);
  if (roots.length === 0 && page.topology.nodes.length > 0) {
    let minDeg = Number.POSITIVE_INFINITY;
    for (const id of nodeIds) minDeg = Math.min(minDeg, inDegree.get(id) ?? 0);
    roots = page.topology.nodes.map((n) => n.id).filter((id) => (inDegree.get(id) ?? 0) === minDeg);
  }

  const visited = new Set<string>();
  const queue: string[] = [];
  for (const r of roots) {
    if (!killedNodeIds.has(r) && !visited.has(r)) {
      visited.add(r);
      queue.push(r);
    }
  }
  while (queue.length > 0) {
    const cur = queue.shift() as string;
    if (killedNodeIds.has(cur)) continue;
    for (const next of outgoing.get(cur) ?? []) {
      if (killedNodeIds.has(next) || visited.has(next)) continue;
      visited.add(next);
      queue.push(next);
    }
  }
  return visited;
}

function derivePlaybackMetrics(
  doc: ArchitectureDocument | null,
  pageId: string | undefined,
  nodeStats: readonly SimulationNodeStat[],
  killedNodeIds: ReadonlySet<string>,
  speed: PlaybackSpeed,
  hasRun: boolean
): {
  edgeMetrics: Map<string, CanvasEdgeTrafficMetric>;
  unreachableNodeIds: Set<string>;
} {
  const edgeMetrics = new Map<string, CanvasEdgeTrafficMetric>();
  const unreachableNodeIds = new Set<string>();
  const page = doc?.pages.find((p) => p.id === pageId) ?? doc?.pages[0];
  if (!page) return { edgeMetrics, unreachableNodeIds };

  const emptySet = new Set<string>();
  const baselineReachable = computeReachableNodes(page, emptySet);
  const aliveReachable =
    killedNodeIds.size > 0 ? computeReachableNodes(page, killedNodeIds) : baselineReachable;

  if (killedNodeIds.size > 0) {
    for (const id of baselineReachable) {
      if (!killedNodeIds.has(id) && !aliveReachable.has(id)) {
        unreachableNodeIds.add(id);
      }
    }
  }

  const statById = new Map<string, SimulationNodeStat>();
  for (const s of nodeStats) statById.set(s.node_id, s);
  const baseDur = Math.max(0.5, Number((1.8 / speed).toFixed(2)));

  for (const edge of page.topology.edges) {
    const srcKilled = killedNodeIds.has(edge.from);
    const tgtKilled = killedNodeIds.has(edge.to);
    const srcDown = unreachableNodeIds.has(edge.from);
    const tgtDown = unreachableNodeIds.has(edge.to);
    const srcStat = statById.get(edge.from);
    const tgtStat = statById.get(edge.to);

    if (srcKilled || srcDown) {
      edgeMetrics.set(edge.id, {
        speedSec: baseDur,
        packetCount: 0,
        severity: "dead"
      });
      continue;
    }

    if (tgtKilled) {
      edgeMetrics.set(edge.id, {
        speedSec: Number((baseDur * 1.45).toFixed(2)),
        packetCount: 2,
        severity: "error"
      });
      continue;
    }

    if (tgtDown) {
      edgeMetrics.set(edge.id, {
        speedSec: baseDur,
        packetCount: 0,
        severity: "dead"
      });
      continue;
    }

    if (
      killedNodeIds.size > 0 &&
      hasRun &&
      (srcStat?.visits ?? 0) === 0 &&
      (tgtStat?.visits ?? 0) === 0
    ) {
      edgeMetrics.set(edge.id, {
        speedSec: baseDur,
        packetCount: 0,
        severity: "dead"
      });
      continue;
    }

    const hasError = (srcStat?.errors ?? 0) > 0 || (tgtStat?.errors ?? 0) > 0;
    const isSlow =
      Boolean(srcStat?.is_bottleneck || tgtStat?.is_bottleneck) ||
      (srcStat?.p95_latency_ms ?? 0) > 250 ||
      (tgtStat?.p95_latency_ms ?? 0) > 250;
    const busy = (srcStat?.visits ?? 0) >= 30 || (tgtStat?.visits ?? 0) >= 30;

    edgeMetrics.set(edge.id, {
      speedSec: hasError ? Number((baseDur * 1.45).toFixed(2)) : isSlow ? Number((baseDur * 1.15).toFixed(2)) : baseDur,
      packetCount: hasError || busy || isSlow ? 2 : 1,
      severity: hasError ? "error" : isSlow ? "slow" : "ok"
    });
  }
  return { edgeMetrics, unreachableNodeIds };
}

export const CanvasPlaybackBar: React.FC<CanvasPlaybackBarProps> = ({
  open,
  api,
  docId,
  activePageId,
  document,
  onOverlayChange,
  onClose
}) => {
  const [playing, setPlaying] = useState(true);
  const [speed, setSpeed] = useState<PlaybackSpeed>(1);
  const [chaosMode, setChaosMode] = useState(false);
  const [killedNodeIds, setKilledNodeIds] = useState<Set<string>>(() => new Set());
  const [run, setRun] = useState<SimulationRun | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const reqSeqRef = useRef(0);
  const overlayChangeRef = useRef(onOverlayChange);
  overlayChangeRef.current = onOverlayChange;

  const toggleKillNode = useCallback((nodeId: string) => {
    setKilledNodeIds((prev) => {
      const next = new Set(prev);
      if (next.has(nodeId)) next.delete(nodeId);
      else next.add(nodeId);
      return next;
    });
  }, []);

  const reviveAll = useCallback(() => {
    setKilledNodeIds(new Set());
  }, []);

  const executeSim = useCallback(async () => {
    if (!docId) return;
    const seq = reqSeqRef.current + 1;
    reqSeqRef.current = seq;
    setBusy(true);
    setError(null);
    try {
      const nodeOverrides: Record<string, SimulationNodeOverride> = {};
      for (const id of killedNodeIds) {
        nodeOverrides[id] = { failure_rate_pct: 100 };
      }
      const result = await api.runSimulation(docId, {
        page_id: activePageId,
        seed: 42,
        initial_requests: 120,
        max_events: 10_000,
        node_overrides: Object.keys(nodeOverrides).length > 0 ? nodeOverrides : undefined
      });
      if (reqSeqRef.current === seq) {
        setRun(result);
      }
    } catch (err) {
      if (reqSeqRef.current === seq) {
        setError(err instanceof Error ? err.message : "Traffic playback simulation failed.");
      }
    } finally {
      if (reqSeqRef.current === seq) {
        setBusy(false);
      }
    }
  }, [api, docId, activePageId, killedNodeIds]);

  useEffect(() => {
    if (!open || !docId) return;
    void executeSim();
  }, [open, docId, executeSim]);

  useEffect(() => {
    if (!open) {
      overlayChangeRef.current(null);
      return;
    }
    const stats = run?.metrics?.node_stats ?? [];
    const { edgeMetrics, unreachableNodeIds } = derivePlaybackMetrics(
      document,
      activePageId,
      stats,
      killedNodeIds,
      speed,
      run !== null
    );
    overlayChangeRef.current({
      active: true,
      playing,
      chaosMode,
      killedNodeIds,
      unreachableNodeIds,
      edgeMetrics,
      onToggleKillNode: toggleKillNode
    });
  }, [open, playing, chaosMode, killedNodeIds, speed, document, activePageId, run, toggleKillNode]);

  useEffect(() => () => overlayChangeRef.current(null), []);

  const telemetry = useMemo(() => {
    const m = run?.metrics;
    return {
      p50: m?.p50_latency_ms,
      p95: m?.p95_latency_ms,
      errors: m?.errors ?? 0
    };
  }, [run]);

  const unreachableCount = useMemo(() => {
    const page = document?.pages.find((p) => p.id === activePageId) ?? document?.pages[0];
    if (!page || killedNodeIds.size === 0) return 0;
    const baseline = computeReachableNodes(page, new Set());
    const alive = computeReachableNodes(page, killedNodeIds);
    let count = 0;
    for (const id of baseline) {
      if (!killedNodeIds.has(id) && !alive.has(id)) count += 1;
    }
    return count;
  }, [document, activePageId, killedNodeIds]);

  if (!open) return null;

  return (
    <div
      data-testid="canvas-playback-bar"
      className="p2a-drawer p2a-sh pointer-events-auto absolute bottom-4 left-1/2 z-30 flex max-w-[calc(100vw-32px)] -translate-x-1/2 flex-nowrap items-center gap-2 overflow-x-auto rounded-2xl border px-3 py-1.5 text-[12px] whitespace-nowrap"
    >
      <button
        type="button"
        data-testid="playback-toggle-play"
        onClick={() => setPlaying((v) => !v)}
        className={`inline-flex items-center gap-1 rounded-lg px-2.5 py-1 font-semibold transition ${
          playing ? "p2a-btn-accent" : "p2a-badge-success"
        }`}
      >
        <IcoPlay className="h-3 w-3" />
        <span>{playing ? "Pause" : "Play"}</span>
      </button>

      <button
        type="button"
        data-testid="playback-refresh"
        disabled={busy}
        onClick={() => void executeSim()}
        title="Refresh live Rust simulation"
        className="p2a-btn-card inline-flex items-center rounded-lg border px-2 py-1"
      >
        <IcoRefresh className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
      </button>

      <div className="p2a-bg-ch p2a-bdr flex items-center gap-0.5 rounded-lg border p-0.5">
        {([0.5, 1, 2] as const).map((s) => (
          <button
            key={s}
            type="button"
            data-testid={`playback-speed-${s}`}
            onClick={() => setSpeed(s)}
            className={`rounded-md px-1.5 py-0.5 text-[11px] font-medium ${
              speed === s ? "p2a-bg-aws font-semibold" : "p2a-sub p2a-hov p2a-htxt"
            }`}
          >
            {s}x
          </button>
        ))}
      </div>

      <button
        type="button"
        data-testid="playback-chaos-toggle"
        aria-pressed={chaosMode}
        onClick={() => setChaosMode((v) => !v)}
        className={`inline-flex items-center gap-1 rounded-lg border px-2 py-1 text-[11px] font-semibold transition ${
          chaosMode ? "p2a-badge-danger border-red-500" : "p2a-btn-card p2a-hov p2a-htxt"
        }`}
      >
        <IcoAlert className="h-3.5 w-3.5" />
        <span>{chaosMode ? "Chaos Kill: ON" : "Chaos Kill"}</span>
      </button>

      {killedNodeIds.size > 0 ? (
        <>
          <span
            data-testid="playback-chaos-summary"
            className="p2a-badge-danger rounded-lg border px-2 py-1 font-mono text-[11px] font-semibold"
          >
            {killedNodeIds.size} killed · {unreachableCount} downstream off
          </span>
          <button
            type="button"
            data-testid="playback-revive-all"
            onClick={reviveAll}
            className="p2a-badge-success rounded-lg border px-2 py-1 text-[11px] font-medium"
          >
            Revive All ({killedNodeIds.size})
          </button>
        </>
      ) : null}

      <div className="p2a-bdr flex items-center gap-2 border-l pl-2 text-[11px]">
        {busy && !run ? (
          <span className="p2a-twarn inline-flex items-center gap-1">
            <IcoPulse className="h-3.5 w-3.5 animate-pulse" />
            <span>Simulating...</span>
          </span>
        ) : (
          <>
            <span data-testid="playback-metric-p50" className="p2a-sub font-mono">
              p50 <strong className="p2a-twarn">{(telemetry.p50 ?? 0).toFixed(0)} ms</strong>
            </span>
            <span data-testid="playback-metric-p95" className="p2a-sub font-mono">
              p95 <strong className="p2a-tinf">{(telemetry.p95 ?? 0).toFixed(0)} ms</strong>
            </span>
            <span
              data-testid="playback-metric-errors"
              className={`font-mono ${telemetry.errors > 0 ? "p2a-terr" : "p2a-tok"}`}
            >
              errors <strong>{telemetry.errors}</strong>
            </span>
          </>
        )}
      </div>

      {error ? <span className="p2a-terr max-w-48 truncate text-[11px]">{error}</span> : null}

      <button
        type="button"
        data-testid="playback-close"
        aria-label="Close traffic playback"
        onClick={onClose}
        className="p2a-btn-card ml-1 rounded-lg border px-2 py-0.5 text-[12px] font-semibold"
      >
        ✕
      </button>
    </div>
  );
};
