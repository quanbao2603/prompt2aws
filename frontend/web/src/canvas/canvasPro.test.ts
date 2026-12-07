import React from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchitecturePage, LayoutResult } from "../api/types";
import { CanvasThemeContext } from "../components/canvas/canvasContext";
import { CanvasEdgeRouteContext, OrthogonalRustEdge } from "../components/canvas/OrthogonalRustEdge";
import { PageTabsBar } from "../components/canvas/PageTabsBar";
import { SelectionAlignBar } from "../components/canvas/SelectionAlignBar";
import {
  buildCrossPagePasteOps,
  buildDuplicateTopologyAndPinOps,
  captureClipboardSnapshot,
  computeAlignLayoutOps
} from "./clipboardAlign";
import {
  applyHandleDragWaypoints,
  buildSetEdgeRouteLayoutPatch,
  computeEdgeHandles,
  orthogonalizePreviewPoints,
  snapToGrid
} from "./edgeWaypointBuilder";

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
          CanvasThemeContext.Provider,
          { value: { theme: "light", resolvedTheme: "light" } },
          React.createElement(
            CanvasEdgeRouteContext.Provider,
            { value: onSetWaypoints },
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

  it("duplicates containers/nodes/internal edges with unique IDs, parent & edge remapping, and +40/+40 offset", () => {
    const snap = captureClipboardSnapshot(new Set(["subnet_pub", "alb", "ecs"]), SAMPLE_PAGE, SAMPLE_LAYOUT);
    expect(snap).not.toBeNull();
    // Only internal edge e_alb_ecs (between alb & ecs) is captured; e_ecs_rds is excluded.
    expect(snap!.edges.map((e) => e.id)).toEqual(["e_alb_ecs"]);

    const pageWithExistingCopy: ArchitecturePage = {
      ...SAMPLE_PAGE,
      topology: {
        ...SAMPLE_PAGE.topology,
        nodes: [...SAMPLE_PAGE.topology.nodes, { id: "alb_copy", kind: "service", label: "ALB Copy" }]
      }
    };

    const plan = buildDuplicateTopologyAndPinOps(snap!, pageWithExistingCopy);
    expect(plan.idMap).toEqual({
      subnet_pub: "subnet_pub_copy",
      alb: "alb_copy_2",
      ecs: "ecs_copy"
    });
    expect(plan.topologyOperations).toEqual([
      {
        op: "add_container",
        container: {
          id: "subnet_pub_copy",
          kind: "public_subnet",
          label: "Public Subnet",
          parent: "vpc_1"
        }
      },
      {
        op: "add_node",
        node: {
          id: "alb_copy_2",
          kind: "service",
          label: "ALB",
          parent: "subnet_pub_copy",
          catalog_ref: { slug: "elb_application_load_balancer" }
        }
      },
      {
        op: "add_node",
        node: {
          id: "ecs_copy",
          kind: "service",
          label: "ECS",
          parent: "subnet_pub_copy",
          catalog_ref: { slug: "ecs" }
        }
      },
      {
        op: "add_edge",
        edge: {
          id: "e_alb_ecs_copy",
          from: "alb_copy_2",
          to: "ecs_copy",
          label: "HTTP",
          direction: "one_way"
        }
      }
    ]);
    expect(plan.pinOperations).toEqual([
      {
        op: "pin_container",
        id: "subnet_pub_copy",
        position: { x: 80, y: 110 },
        size: { w: 360, h: 200 }
      },
      {
        op: "pin_node",
        id: "alb_copy_2",
        position: { x: 120, y: 160 }
      },
      {
        op: "pin_node",
        id: "ecs_copy",
        position: { x: 260, y: 200 }
      }
    ]);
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

  it("buildCrossPagePasteOps strips missing parent to null and preserves parent present on targetPage or created in batch (WLP-6D)", () => {
    const snap = captureClipboardSnapshot(new Set(["subnet_pub", "alb", "rds"]), SAMPLE_PAGE, SAMPLE_LAYOUT);
    expect(snap).not.toBeNull();

    // Target page has vpc_1 (so rds keeps vpc_1), but does NOT have subnet_pub's parent if missing,
    // and test when targetPage is empty -> subnet_pub strips vpc_1 to null while alb keeps remapped subnet_pub_p2!
    const emptyTargetPage: ArchitecturePage = {
      id: "page_2",
      name: "Async Tier",
      topology: { containers: [], nodes: [], edges: [] }
    };
    const planEmpty = buildCrossPagePasteOps(
      snap!,
      emptyTargetPage,
      4,
      "sha256:full-p2",
      { subnet_pub: "subnet_pub_p2", alb: "alb_p2", rds: "rds_p2" },
      { targetTopoFp: "sha256:topo-p2" }
    );
    expect(planEmpty.topologyOperations).toEqual([
      expect.objectContaining({
        op: "add_container",
        container: expect.objectContaining({ id: "subnet_pub_p2", parent: null })
      }),
      expect.objectContaining({
        op: "add_node",
        node: expect.objectContaining({ id: "alb_p2", parent: "subnet_pub_p2" })
      }),
      expect.objectContaining({
        op: "add_node",
        node: expect.objectContaining({ id: "rds_p2", parent: null })
      })
    ]);
    expect(planEmpty.topologyPatch.expected_document_revision).toBe(4);
    expect(planEmpty.topologyPatch.patch.target_page_id).toBe("page_2");
    expect(planEmpty.pinPatch?.patch.base_full_fingerprint).toBe("sha256:full-p2");

    // Target page HAS vpc_1 -> rds and subnet_pub preserve parent: "vpc_1".
    const targetWithVpc: ArchitecturePage = {
      id: "page_3",
      name: "Shared VPC",
      topology: { containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }], nodes: [], edges: [] }
    };
    const planWithVpc = buildCrossPagePasteOps(snap!, targetWithVpc, 5, "sha256:full-p3");
    expect(planWithVpc.topologyOperations).toEqual(
      expect.arrayContaining([
        expect.objectContaining({
          op: "add_container",
          container: expect.objectContaining({ id: "subnet_pub_copy", parent: "vpc_1" })
        }),
        expect.objectContaining({
          op: "add_node",
          node: expect.objectContaining({ id: "rds_copy", parent: "vpc_1" })
        })
      ])
    );
  });
});
