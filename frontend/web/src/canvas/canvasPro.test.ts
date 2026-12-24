import React from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchitecturePage, LayoutResult } from "../api/types";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../components/canvas/canvasContext";
import { OrthogonalRustEdge } from "../components/canvas/nodes/OrthogonalRustEdge";
import { PageTabsBar } from "../components/canvas/controls/PageTabsBar";
import { SelectionAlignBar } from "../components/canvas/controls/SelectionAlignBar";
import {
  captureClipboardSnapshot,
  computeAlignLayoutOps
} from "./patches/clipboardAlign";
import {
  applyHandleDragWaypoints,
  buildSetEdgeRouteLayoutPatch,
  computeEdgeHandles,
  orthogonalizePreviewPoints,
  snapToGrid
} from "./patches/edgeWaypointBuilder";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const SAMPLE_PAGE: ArchitecturePage = {
  id: "page_main",
  name: "Main",
  topology: {
    containers: [
      { id: "vpc_1", kind: "vpc", label: "Main VPC" },
      { id: "subnet_pub", kind: "public_subnet", label: "Public Subnet", parent: "vpc_1" }
    ],
    nodes: [
      {
        id: "alb",
        kind: "service",
        label: "ALB",
        parent: "subnet_pub",
        catalog_ref: { slug: "elb_application_load_balancer" }
      },
      {
        id: "ecs",
        kind: "service",
        label: "ECS",
        parent: "subnet_pub",
        catalog_ref: { slug: "ecs" }
      },
      {
        id: "rds",
        kind: "database",
        label: "RDS",
        parent: "vpc_1",
        catalog_ref: { slug: "rds" }
      }
    ],
    edges: [
      { id: "e_alb_ecs", from: "alb", to: "ecs", direction: "one_way", label: "HTTP" },
      { id: "e_ecs_rds", from: "ecs", to: "rds", direction: "one_way", label: "SQL" }
    ]
  },
  layout_overrides: {
    edges: {
      e_alb_ecs: {
        source_port: { side: "right", offset: 0.5 },
        target_port: { side: "left", offset: 0.5 },
        waypoints: [{ x: 240, y: 120 }],
        label_offset: { x: 10, y: -12 },
        color: "#0ea5e9"
      }
    }
  }
};

const SAMPLE_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 800, h: 500 },
  topology_fingerprint: "sha256:topo",
  full_fingerprint: "sha256:full",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 600, h: 360 },
      header_rect: { x: 20, y: 20, w: 600, h: 28 },
      content_rect: { x: 32, y: 56, w: 576, h: 312 }
    },
    subnet_pub: {
      outer_rect: { x: 40, y: 70, w: 360, h: 200 },
      header_rect: { x: 40, y: 70, w: 360, h: 28 },
      content_rect: { x: 52, y: 106, w: 336, h: 152 }
    }
  },
  nodes: {
    alb: {
      body_rect: { x: 80, y: 120, w: 60, h: 60 },
      label_rect: { x: 80, y: 184, w: 60, h: 16 },
      label_lines: ["ALB"]
    },
    ecs: {
      body_rect: { x: 220, y: 160, w: 80, h: 80 },
      label_rect: { x: 220, y: 244, w: 80, h: 16 },
      label_lines: ["ECS"]
    },
    rds: {
      body_rect: { x: 420, y: 150, w: 60, h: 60 },
      label_rect: { x: 420, y: 214, w: 60, h: 16 },
      label_lines: ["RDS"]
    }
  },
  edges: {}
};

describe("Wave U5 Canvas Pro: edgeWaypointBuilder", () => {
  it("snaps coordinates to 10px grid and computes bend + segment midpoint handles", () => {
    expect(snapToGrid(144)).toBe(140);
    expect(snapToGrid(146)).toBe(150);
    expect(snapToGrid(-4)).toBe(0);

    const points = [
      { x: 100, y: 100 },
      { x: 200, y: 100 },
      { x: 200, y: 220 },
      { x: 320, y: 220 }
    ];
    const handles = computeEdgeHandles(points);
    expect(handles.filter((h) => h.kind === "bend")).toEqual([
      { key: "bend-1", kind: "bend", x: 200, y: 100, pointIndex: 1, insertAtIndex: 0 },
      { key: "bend-2", kind: "bend", x: 200, y: 220, pointIndex: 2, insertAtIndex: 1 }
    ]);
    expect(handles.filter((h) => h.kind === "segment").map((h) => ({ x: h.x, y: h.y }))).toEqual([
      { x: 150, y: 100 },
      { x: 200, y: 160 },
      { x: 260, y: 220 }
    ]);

    const draggedBend = applyHandleDragWaypoints(points, handles[0], { x: 234, y: 96 }, 10);
    expect(draggedBend).toEqual([
      { x: 230, y: 100 },
      { x: 200, y: 220 }
    ]);

    const segHandle = handles.find((h) => h.key === "seg-1")!;
    const draggedSeg = applyHandleDragWaypoints(points, segHandle, { x: 254, y: 166 }, 10);
    expect(draggedSeg).toEqual([
      { x: 200, y: 100 },
      { x: 250, y: 170 },
      { x: 200, y: 220 }
    ]);

    const preview = orthogonalizePreviewPoints(points[0], [{ x: 250, y: 170 }], points[3]);
    expect(preview[0]).toEqual(points[0]);
    expect(preview[preview.length - 1]).toEqual(points[3]);
    for (let i = 1; i < preview.length; i += 1) {
      expect(preview[i].x === preview[i - 1].x || preview[i].y === preview[i - 1].y).toBe(true);
    }
  });

  it("preserves source_port, target_port, label_offset, and color on SetEdgeRoute and on waypoint clear", () => {
    const existing = SAMPLE_PAGE.layout_overrides?.edges?.e_alb_ecs;
    const patch = buildSetEdgeRouteLayoutPatch(
      "page_main",
      5,
      "sha256:full",
      "e_alb_ecs",
      [{ x: 244, y: 136 }],
      existing,
      "req-edge-1"
    );
    expect(patch.patch.patch_kind).toBe("layout");
    expect(patch.patch.operations).toEqual([
      {
        op: "set_edge_route",
        id: "e_alb_ecs",
        source_port: { side: "right", offset: 0.5 },
        target_port: { side: "left", offset: 0.5 },
        waypoints: [{ x: 240, y: 140 }],
        label_offset: { x: 10, y: -12 },
        color: "#0ea5e9"
      }
    ]);

    const cleared = buildSetEdgeRouteLayoutPatch(
      "page_main",
      6,
      "sha256:full2",
      "e_alb_ecs",
      [],
      existing,
      "req-edge-clear"
    );
    expect(cleared.patch.operations[0]).toEqual({
      op: "set_edge_route",
      id: "e_alb_ecs",
      source_port: { side: "right", offset: 0.5 },
      target_port: { side: "left", offset: 0.5 },
      waypoints: [],
      label_offset: { x: 10, y: -12 },
      color: "#0ea5e9"
    });
  });

  it("renders waypoint handles when OrthogonalRustEdge is selected and clears on double-click", () => {
    const onSetWaypoints = vi.fn();
    const { container } = render(
      React.createElement(
        ReactFlowProvider,
        null,
        React.createElement(
          CanvasInteractionContext.Provider,
          { value: { ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light", onSetEdgeWaypoints: onSetWaypoints } },
          React.createElement(
            "svg",
            null,
            React.createElement(OrthogonalRustEdge, {
              id: "e_alb_ecs",
              source: "alb",
              target: "ecs",
              sourceX: 140,
              sourceY: 150,
              targetX: 220,
              targetY: 200,
              sourcePosition: Position.Right,
              targetPosition: Position.Left,
              selected: true,
              data: {
                points: [
                  { x: 140, y: 150 },
                  { x: 180, y: 150 },
                  { x: 180, y: 200 },
                  { x: 220, y: 200 }
                ]
              }
            })
          )
        )
      )
    );

    const handle0 = container.querySelector('[data-testid="edge-waypoint-handle-e_alb_ecs-0"]');
    expect(handle0).toBeTruthy();
    fireEvent.doubleClick(handle0!);
    expect(onSetWaypoints).toHaveBeenCalledWith("e_alb_ecs", []);
  });
});

describe("Wave U5 Canvas Pro: alignment & RAM-only clipboard", () => {
  it("computes all 6 alignment modes as pure LayoutOperations with zero topology mutation", () => {
    // alb: (80,120,60x60 -> r=140,b=180), ecs: (220,160,80x80 -> r=300,b=240)
    // Combined bounds: minX=80, maxRight=300, centerX=190, minY=120, maxBottom=240, middleY=180
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "left")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 80, y: 120 } },
      { op: "pin_node", id: "ecs", position: { x: 80, y: 160 } }
    ]);
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "center_h")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 160, y: 120 } },
      { op: "pin_node", id: "ecs", position: { x: 150, y: 160 } }
    ]);
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "right")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 240, y: 120 } },
      { op: "pin_node", id: "ecs", position: { x: 220, y: 160 } }
    ]);
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "top")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 80, y: 120 } },
      { op: "pin_node", id: "ecs", position: { x: 220, y: 120 } }
    ]);
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "middle_v")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 80, y: 150 } },
      { op: "pin_node", id: "ecs", position: { x: 220, y: 140 } }
    ]);
    expect(computeAlignLayoutOps(["alb", "ecs"], SAMPLE_LAYOUT, "bottom")).toEqual([
      { op: "pin_node", id: "alb", position: { x: 80, y: 180 } },
      { op: "pin_node", id: "ecs", position: { x: 220, y: 160 } }
    ]);

    expect(computeAlignLayoutOps(["alb"], SAMPLE_LAYOUT, "left")).toEqual([]);
  });

  it("captures selected containers, nodes, and strictly internal connecting edges into RAM snapshot", () => {
    const snap = captureClipboardSnapshot(new Set(["subnet_pub", "alb", "ecs"]), SAMPLE_PAGE, SAMPLE_LAYOUT);
    expect(snap).not.toBeNull();
    expect(snap!.containers.map((c) => c.container.id)).toEqual(["subnet_pub"]);
    expect(snap!.nodes.map((n) => n.node.id)).toEqual(["alb", "ecs"]);
    // Only internal edge e_alb_ecs (between alb & ecs) is captured; e_ecs_rds is excluded.
    expect(snap!.edges.map((e) => e.id)).toEqual(["e_alb_ecs"]);
  });

  it("renders PageTabsBar and SelectionAlignBar interactions cleanly", () => {
    const onSelectPage = vi.fn();
    const onAddPage = vi.fn();
    const onRenamePage = vi.fn();
    const onDeletePage = vi.fn();

    render(
      React.createElement(PageTabsBar, {
        pages: [
          SAMPLE_PAGE,
          { id: "page_2", name: "Data Tier", topology: { containers: [], nodes: [], edges: [] } }
        ],
        activePageId: "page_main",
        onSelectPage,
        onAddPage,
        onRenamePage,
        onDeletePage
      })
    );

    fireEvent.click(screen.getByTestId("page-tab-page_2"));
    expect(onSelectPage).toHaveBeenCalledWith("page_2");

    fireEvent.click(screen.getByTestId("page-add-btn"));
    expect(onAddPage).toHaveBeenCalledWith("Page 3");

    fireEvent.doubleClick(screen.getByTestId("page-tab-page_2"));
    const renameInput = screen.getByTestId("page-rename-input-page_2") as HTMLInputElement;
    fireEvent.change(renameInput, { target: { value: "Analytics" } });
    fireEvent.keyDown(renameInput, { key: "Enter" });
    expect(onRenamePage).toHaveBeenCalledWith("page_2", "Analytics");

    // Empty page_2 deletes directly without confirmation; non-empty page_main requires confirmation.
    fireEvent.click(screen.getByTestId("page-delete-btn-page_2"));
    expect(onDeletePage).toHaveBeenCalledWith("page_2", false);

    fireEvent.click(screen.getByTestId("page-delete-btn-page_main"));
    expect(screen.getByTestId("page-delete-confirm")).toBeTruthy();
    fireEvent.click(screen.getByTestId("page-delete-confirm-yes"));
    expect(onDeletePage).toHaveBeenCalledWith("page_main", true);

    const onAlign = vi.fn();
    render(React.createElement(SelectionAlignBar, { selectedCount: 2, onAlign }));
    fireEvent.click(screen.getByTestId("align-center_h"));
    expect(onAlign).toHaveBeenCalledWith("center_h");
  });

  it("supports visible rename button, single commit on confirm, Escape cancel, and auto-rename on add", () => {
    const onAddPage = vi.fn();
    const onRenamePage = vi.fn();
    const pages = [
      SAMPLE_PAGE,
      { id: "page_2", name: "Data Tier", topology: { containers: [], nodes: [], edges: [] } }
    ];
    const { rerender } = render(
      React.createElement(PageTabsBar, {
        pages,
        activePageId: "page_main",
        onSelectPage: vi.fn(),
        onAddPage,
        onRenamePage,
        onDeletePage: vi.fn()
      })
    );

    fireEvent.click(screen.getByTestId("page-rename-btn-page_main"));
    const input = screen.getByTestId("page-rename-input-page_main") as HTMLInputElement;
    fireEvent.change(input, { target: { value: "Networking" } });
    const confirmBtn = screen.getByTestId("page-rename-confirm-page_main");
    fireEvent.mouseDown(confirmBtn);
    fireEvent.click(confirmBtn);
    fireEvent.blur(input);
    expect(onRenamePage).toHaveBeenCalledTimes(1);
    expect(onRenamePage).toHaveBeenCalledWith("page_main", "Networking");

    onRenamePage.mockClear();
    fireEvent.doubleClick(screen.getByTestId("page-tab-page_2"));
    const input2 = screen.getByTestId("page-rename-input-page_2") as HTMLInputElement;
    fireEvent.change(input2, { target: { value: "Ignored" } });
    fireEvent.keyDown(input2, { key: "Escape" });
    fireEvent.blur(input2);
    expect(onRenamePage).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("page-add-btn"));
    expect(onAddPage).toHaveBeenCalledWith("Page 3");
    const pagesAfterAdd = [
      ...pages,
      { id: "page_3", name: "Page 3", topology: { containers: [], nodes: [], edges: [] } }
    ];
    rerender(
      React.createElement(PageTabsBar, {
        pages: pagesAfterAdd,
        activePageId: "page_3",
        onSelectPage: vi.fn(),
        onAddPage,
        onRenamePage,
        onDeletePage: vi.fn()
      })
    );
    const newInput = screen.getByTestId("page-rename-input-page_3") as HTMLInputElement;
    fireEvent.change(newInput, { target: { value: "Data Pipeline" } });
    fireEvent.keyDown(newInput, { key: "Enter" });
    expect(onRenamePage).toHaveBeenCalledTimes(1);
    expect(onRenamePage).toHaveBeenCalledWith("page_3", "Data Pipeline");
  });

  it("lets Ctrl+K / Meta+K bubble out of inline page rename while stopping ordinary keys", () => {
    const onAddPage = vi.fn();
    const onRenamePage = vi.fn();
    const pages = [
      SAMPLE_PAGE,
      { id: "page_2", name: "Page 2", topology: { containers: [], nodes: [], edges: [] } }
    ];
    const { rerender } = render(
      React.createElement(PageTabsBar, {
        pages,
        activePageId: "page_main",
        onSelectPage: vi.fn(),
        onAddPage,
        onRenamePage,
        onDeletePage: vi.fn()
      })
    );

    fireEvent.click(screen.getByTestId("page-add-btn"));
    expect(onAddPage).toHaveBeenCalledWith("Page 3");
    const pagesAfterAdd = [
      ...pages,
      { id: "page_3", name: "Page 3", topology: { containers: [], nodes: [], edges: [] } }
    ];
    rerender(
      React.createElement(PageTabsBar, {
        pages: pagesAfterAdd,
        activePageId: "page_3",
        onSelectPage: vi.fn(),
        onAddPage,
        onRenamePage,
        onDeletePage: vi.fn()
      })
    );
    const input = screen.getByTestId("page-rename-input-page_3") as HTMLInputElement;

    // Ordinary key stops propagation from bubbling to window
    const winOrdinarySpy = vi.fn();
    window.addEventListener("keydown", winOrdinarySpy);
    fireEvent.keyDown(input, { key: "l" });
    expect(winOrdinarySpy).not.toHaveBeenCalled();
    window.removeEventListener("keydown", winOrdinarySpy);

    // Unchanged Ctrl+K exits rename mode (no redundant rename) and bubbles to window
    const winCtrlKSpy = vi.fn();
    window.addEventListener("keydown", winCtrlKSpy);
    fireEvent.keyDown(input, { key: "k", ctrlKey: true });
    expect(winCtrlKSpy).toHaveBeenCalledTimes(1);
    expect(onRenamePage).not.toHaveBeenCalled();
    expect(screen.queryByTestId("page-rename-input-page_3")).toBeNull();

    // Changed name + Meta+K commits the rename and bubbles to window
    fireEvent.click(screen.getByTestId("page-rename-btn-page_3"));
    const input2 = screen.getByTestId("page-rename-input-page_3") as HTMLInputElement;
    fireEvent.change(input2, { target: { value: "Data Layer" } });
    fireEvent.keyDown(input2, { key: "k", metaKey: true });
    expect(winCtrlKSpy).toHaveBeenCalledTimes(2);
    expect(onRenamePage).toHaveBeenCalledTimes(1);
    expect(onRenamePage).toHaveBeenCalledWith("page_3", "Data Layer");
    window.removeEventListener("keydown", winCtrlKSpy);
  });
});
