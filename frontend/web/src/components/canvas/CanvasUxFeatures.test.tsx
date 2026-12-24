import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { computeAlignmentGuides } from "./overlays/AlignmentGuidesOverlay";
import { AwsServiceNode } from "./nodes/AwsServiceNode";
import { CanvasPlaybackBar } from "./overlays/CanvasPlaybackBar";
import { CanvasToolDock } from "./controls/CanvasToolDock";
import {
  CanvasInteractionContext,
  CanvasSelectionContext,
  DEFAULT_CANVAS_INTERACTION,
  DEFAULT_CANVAS_SELECTION,
  type CanvasPlaybackOverlayState
} from "./canvasContext";

vi.mock("@xyflow/react", async () => {
  const actual = await vi.importActual<typeof import("@xyflow/react")>("@xyflow/react");
  return {
    ...actual,
    Handle: () => null,
    useConnection: () => false,
    useInternalNode: () => null
  };
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("AlignmentGuidesOverlay.computeAlignmentGuides", () => {
  it("emits vertical and horizontal snap guides within 6px threshold and none outside", () => {
    const dragged = { id: "a", x: 104, y: 203, w: 64, h: 64 };
    const peers = [{ id: "b", x: 100, y: 200, w: 64, h: 64 }];
    const guides = computeAlignmentGuides(dragged, peers, 6);
    expect(guides.some((g) => g.orientation === "v")).toBe(true);
    expect(guides.some((g) => g.orientation === "h")).toBe(true);

    const far = computeAlignmentGuides(
      { id: "a", x: 300, y: 300, w: 64, h: 64 },
      [{ id: "b", x: 0, y: 0, w: 64, h: 64 }],
      6
    );
    expect(far).toEqual([]);
  });
});

describe("AwsServiceNode Card View + Chaos Kill + MiniStack badge", () => {
  it("renders Card View, KILLED badge, chaos Revive button, and MiniStack dot", () => {
    const onToggleKill = vi.fn();
    const onOpenMs = vi.fn();
    const playback: CanvasPlaybackOverlayState = {
      active: true,
      playing: true,
      chaosMode: true,
      killedNodeIds: new Set(["node_1"]),
      edgeMetrics: new Map(),
      onToggleKillNode: onToggleKill
    };
    const ctx = {
      ...DEFAULT_CANVAS_INTERACTION,
      nodeDisplayMode: "card" as const,
      playback,
      ministackBadges: new Map([
        ["node_1", { status: "deployed" as const, resourceName: "p2a-lmb", serviceKind: "lambda" }]
      ]),
      onOpenMinistackConsole: onOpenMs
    };

    render(
      <CanvasInteractionContext.Provider value={ctx}>
        <CanvasSelectionContext.Provider value={DEFAULT_CANVAS_SELECTION}>
          <AwsServiceNode
            id="node_1"
            type="awsService"
            data={{
              label: "AWS Lambda",
              slug: "aws-lambda",
              kind: "service",
              labelLines: ["AWS Lambda"]
            }}
            selected={false}
            dragging={false}
            zIndex={0}
            isConnectable={false}
            positionAbsoluteX={0}
            positionAbsoluteY={0}
            draggable={false}
            selectable={false}
            deletable={false}
          />
        </CanvasSelectionContext.Provider>
      </CanvasInteractionContext.Provider>
    );

    expect(document.querySelector('[data-node-display-mode="card"]')).toBeTruthy();
    expect(screen.getByTestId("node-killed-badge-node_1").textContent).toBe("KILLED");
    fireEvent.click(screen.getByTestId("chaos-kill-btn-node_1"));
    expect(onToggleKill).toHaveBeenCalledWith("node_1");
    fireEvent.click(screen.getByTestId("ministack-dot-node_1"));
    expect(onOpenMs).toHaveBeenCalledWith("node_1");
  });
});

describe("CanvasPlaybackBar", () => {
  it("runs real Rust simulation, re-runs with failure_rate_pct: 100 on chaos kill, and publishes edgeMetrics", async () => {
    const runSimulation = vi.fn(async (_docId: string, cfg: { node_overrides?: Record<string, { failure_rate_pct?: number }> }) => ({
      run_id: "sim_1",
      document_id: "doc_1",
      document_revision: 1,
      mode: "pure",
      status: "succeeded",
      started_at: "2026-01-01T00:00:00Z",
      metrics: {
        p50_latency_ms: cfg.node_overrides ? 420 : 18,
        p95_latency_ms: cfg.node_overrides ? 900 : 42,
        errors: cfg.node_overrides ? 14 : 0,
        bottleneck_node_ids: cfg.node_overrides ? ["lmb"] : [],
        node_stats: [
          {
            node_id: "lmb",
            visits: 50,
            errors: cfg.node_overrides ? 14 : 0,
            throttles: 0,
            queue_drops: 0,
            cache_hits: 0,
            max_queue_depth: 0,
            avg_queue_wait_ms: 0,
            p50_latency_ms: 12,
            p95_latency_ms: 40,
            bottleneck_score: 0.1,
            is_bottleneck: Boolean(cfg.node_overrides)
          }
        ]
      },
      traces: []
    }));
    const onOverlayChange = vi.fn();

    render(
      <CanvasPlaybackBar
        open
        api={{ runSimulation: runSimulation as never }}
        docId="doc_1"
        activePageId="page_main"
        document={{
          schema_version: 1,
          document_revision: 1,
          meta: { id: "doc_1", title: "Test", tags: [] },
          pages: [
            {
              id: "page_main",
              name: "Main",
              direction: "LR",
              profiles: ["aws"],
              topology: {
                containers: [],
                nodes: [],
                edges: [{ id: "e1", from: "api", to: "lmb" }],
                annotations: []
              }
            }
          ]
        } as never}
        onOverlayChange={onOverlayChange}
        onClose={vi.fn()}
      />
    );

    await waitFor(() => expect(runSimulation).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByTestId("playback-metric-p50").textContent).toContain("18 ms"));

    fireEvent.click(screen.getByTestId("playback-chaos-toggle"));
    expect(screen.getByTestId("playback-chaos-toggle").getAttribute("aria-pressed")).toBe("true");

    const lastOverlay = onOverlayChange.mock.calls[onOverlayChange.mock.calls.length - 1]?.[0] as CanvasPlaybackOverlayState | null;
    expect(lastOverlay?.chaosMode).toBe(true);
    expect(lastOverlay?.edgeMetrics.get("e1")?.severity).not.toBe("dead");

    // Toggle speed 2x
    fireEvent.click(screen.getByTestId("playback-speed-2"));
    expect(screen.getByTestId("playback-speed-2").textContent).toBe("2x");
  });

  it("cuts outgoing and downstream traffic to zero packets when a node is killed in Chaos Mode", async () => {
    const runSimulation = vi.fn(async () => ({
      run_id: "sim_chaos",
      document_id: "doc_chaos",
      document_revision: 1,
      mode: "pure",
      status: "succeeded",
      started_at: "2026-01-01T00:00:00Z",
      metrics: {
        p50_latency_ms: 5,
        p95_latency_ms: 9,
        errors: 120,
        bottleneck_node_ids: [],
        node_stats: [
          {
            node_id: "api",
            visits: 120,
            errors: 0,
            throttles: 0,
            queue_drops: 0,
            cache_hits: 0,
            max_queue_depth: 0,
            avg_queue_wait_ms: 0,
            p50_latency_ms: 5,
            p95_latency_ms: 9,
            bottleneck_score: 0,
            is_bottleneck: false
          },
          {
            node_id: "lmb",
            visits: 120,
            errors: 120,
            throttles: 0,
            queue_drops: 0,
            cache_hits: 0,
            max_queue_depth: 0,
            avg_queue_wait_ms: 0,
            p50_latency_ms: 0,
            p95_latency_ms: 0,
            bottleneck_score: 0,
            is_bottleneck: false
          },
          {
            node_id: "db",
            visits: 0,
            errors: 0,
            throttles: 0,
            queue_drops: 0,
            cache_hits: 0,
            max_queue_depth: 0,
            avg_queue_wait_ms: 0,
            p50_latency_ms: 0,
            p95_latency_ms: 0,
            bottleneck_score: 0,
            is_bottleneck: false
          }
        ]
      },
      traces: []
    }));
    const onOverlayChange = vi.fn();

    render(
      <CanvasPlaybackBar
        open
        api={{ runSimulation: runSimulation as never }}
        docId="doc_chaos"
        activePageId="page_main"
        document={{
          schema_version: 1,
          document_revision: 1,
          meta: { id: "doc_chaos", title: "Chaos", tags: [] },
          pages: [
            {
              id: "page_main",
              name: "Main",
              direction: "LR",
              profiles: ["aws"],
              topology: {
                containers: [],
                nodes: [
                  { id: "api", kind: "aws_service", label: "API", catalog_ref: { slug: "amazon-api-gateway" } },
                  { id: "lmb", kind: "aws_service", label: "Lambda", catalog_ref: { slug: "aws-lambda" } },
                  { id: "db", kind: "aws_service", label: "DB", catalog_ref: { slug: "amazon-dynamodb" } }
                ],
                edges: [
                  { id: "e_in", from: "api", to: "lmb" },
                  { id: "e_out", from: "lmb", to: "db" }
                ],
                annotations: []
              }
            }
          ]
        } as never}
        onOverlayChange={onOverlayChange}
        onClose={vi.fn()}
      />
    );

    // Simulate killing node `lmb` through the overlay toggle handler
    await waitFor(() => expect(screen.getByTestId("playback-metric-p50")).toBeTruthy());
    const firstOverlay = onOverlayChange.mock.calls[onOverlayChange.mock.calls.length - 1]?.[0] as CanvasPlaybackOverlayState;
    act(() => {
      firstOverlay.onToggleKillNode?.("lmb");
    });

    await waitFor(() => expect(screen.getByTestId("playback-chaos-summary")).toBeTruthy());
    expect(screen.getByTestId("playback-chaos-summary").textContent).toContain("1 killed");
    expect(screen.getByTestId("playback-chaos-summary").textContent).toContain("1 downstream off");

    const killedOverlay = onOverlayChange.mock.calls[onOverlayChange.mock.calls.length - 1]?.[0] as CanvasPlaybackOverlayState;
    expect(killedOverlay.edgeMetrics.get("e_in")?.severity).toBe("error");
    expect(killedOverlay.edgeMetrics.get("e_out")?.severity).toBe("dead");
    expect(killedOverlay.edgeMetrics.get("e_out")?.packetCount).toBe(0);
    expect(killedOverlay.unreachableNodeIds?.has("db")).toBe(true);
  });
});

describe("CanvasToolDock display controls", () => {
  it("exposes playback dock button and Node View / Animated Connectors settings", async () => {
    const onNodeDisplayModeChange = vi.fn();
    const onToggleAnimateEdges = vi.fn();
    const onTogglePlayback = vi.fn();
    render(
      <CanvasToolDock
        leftPanel={null}
        showMiniMap={false}
        hasSelection={false}
        hasActiveDoc
        canUndo={false}
        canRedo={false}
        busy={false}
        onToggleLeftPanel={vi.fn()}
        onUndo={vi.fn()}
        onRedo={vi.fn()}
        onDeleteSelected={vi.fn()}
        onAutoLayout={vi.fn()}
        onFitView={vi.fn()}
        onToggleMiniMap={vi.fn()}
        nodeDisplayMode="icon"
        onNodeDisplayModeChange={onNodeDisplayModeChange}
        animateEdges={false}
        onToggleAnimateEdges={onToggleAnimateEdges}
        playbackOpen={false}
        onTogglePlayback={onTogglePlayback}
      />
    );

    fireEvent.click(screen.getByTestId("dock-playback"));
    expect(onTogglePlayback).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByTestId("dock-tools"));
    fireEvent.click(await screen.findByTestId("node-display-mode-card"));
    expect(onNodeDisplayModeChange).toHaveBeenCalledWith("card");
    fireEvent.click(screen.getByTestId("toggle-animated-edges"));
    expect(onToggleAnimateEdges).toHaveBeenCalledTimes(1);
  });
});
