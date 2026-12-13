import React from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { execExportArtifact, execExportBundle } from "../api/artifactDownload";
import { createDocumentApi } from "../api/documentApi";
import type { DocumentApiPort } from "../api/client";
import type { ArchitectureDocument, ArchitecturePage, LayoutResult } from "../api/types";
import { SelectionAlignBar } from "../components/canvas/SelectionAlignBar";
import {
  buildAlignLayoutPatch,
  computeAlignLayoutOps,
  computeAlignLayoutResult
} from "./clipboardAlign";
import {
  buildSetEdgeRouteLayoutPatch,
  buildSetEdgeRoutingStyleLayoutPatch
} from "./edgeWaypointBuilder";
import { buildBatchPinLayoutPatch } from "./pinPatchBuilder";
import { buildStyledRustEdgeSvgPath, computeStyledEdgeArrows } from "./rustEdgePath";
import { layoutResultToReactFlow } from "./viewModel";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const PAGE_WITH_ANNOTATIONS: ArchitecturePage = {
  id: "page_main",
  name: "Main",
  topology: {
    containers: [
      { id: "vpc_1", kind: "vpc", label: "VPC" },
      { id: "sub_a", kind: "public_subnet", label: "Sub A", parent: "vpc_1" }
    ],
    nodes: [
      { id: "n1", kind: "aws_service", label: "N1", parent: "sub_a" },
      { id: "n2", kind: "aws_service", label: "N2", parent: "sub_a" },
      { id: "n3", kind: "aws_service", label: "N3", parent: "sub_a" }
    ],
    edges: [{ id: "e1", from: "n1", to: "n2", direction: "one_way", label: "HTTPS" }],
    annotations: [
      { id: "ann_1", kind: "legend", text: "Line 1\nLine 2", attach_to: "n1", parent: "vpc_1" }
    ]
  },
  layout_overrides: {
    edges: {
      e1: {
        source_port: { side: "right", offset: 0.5 },
        target_port: { side: "left", offset: 0.5 },
        waypoints: [{ x: 180, y: 120 }],
        label_offset: { x: 4, y: -8 },
        color: "#0ea5e9",
        routing_style: "bezier"
      }
    }
  }
};

const LAYOUT_U9: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 800, h: 500 },
  topology_fingerprint: "sha256:topo",
  full_fingerprint: "sha256:full",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 680, h: 360 },
      header_rect: { x: 20, y: 20, w: 680, h: 28 },
      content_rect: { x: 32, y: 56, w: 656, h: 312 }
    },
    sub_a: {
      outer_rect: { x: 40, y: 70, w: 600, h: 260 },
      header_rect: { x: 40, y: 70, w: 600, h: 28 },
      content_rect: { x: 52, y: 106, w: 576, h: 212 }
    }
  },
  nodes: {
    n1: { body_rect: { x: 60, y: 120, w: 60, h: 60 }, label_rect: { x: 60, y: 184, w: 60, h: 16 }, label_lines: ["N1"] },
    n2: { body_rect: { x: 180, y: 160, w: 80, h: 60 }, label_rect: { x: 180, y: 224, w: 80, h: 16 }, label_lines: ["N2"] },
    n3: { body_rect: { x: 420, y: 140, w: 60, h: 60 }, label_rect: { x: 420, y: 204, w: 60, h: 16 }, label_lines: ["N3"] }
  },
  edges: {
    e1: {
      points: [
        { x: 120, y: 150 },
        { x: 150, y: 150 },
        { x: 150, y: 190 },
        { x: 180, y: 190 }
      ],
      routing_style: "bezier"
    }
  },
  annotations: {
    ann_1: {
      id: "ann_1",
      kind: "legend",
      parent: "vpc_1",
      attach_to: "n1",
      rect: { x: 520, y: 260, w: 160, h: 72 },
      lines: ["Line 1", "Line 2"],
      pinned: false
    }
  }
};

describe("Wave U9-1..U9-4 pure logic", () => {
  it("U9-1: renders distinct SVG paths for orthogonal, smooth_step, bezier, and straight with matching arrow tangents", () => {
    const pts = [
      { x: 100, y: 100 },
      { x: 200, y: 100 },
      { x: 200, y: 220 },
      { x: 340, y: 220 }
    ];
    const ortho = buildStyledRustEdgeSvgPath(pts, "orthogonal", { endPullback: 3 });
    expect(ortho).not.toContain("Q ");
    expect(ortho).not.toContain("C ");
    expect(ortho).toContain("L 200 100 L 200 220 L 337 220");

    const smooth = buildStyledRustEdgeSvgPath(pts, "smooth_step", { endPullback: 3 });
    expect(smooth).toContain("Q 200 100");
    expect(smooth).toContain("Q 200 220");

    const bezier = buildStyledRustEdgeSvgPath(pts, "bezier", { endPullback: 3 });
    expect(bezier).toContain(" C ");
    expect(bezier).not.toContain("Q ");

    const bezier2pt = buildStyledRustEdgeSvgPath([{ x: 0, y: 0 }, { x: 100, y: 80 }], "bezier");
    expect(bezier2pt).toContain(" C ");

    const straight = buildStyledRustEdgeSvgPath(pts, "straight");
    expect(straight).toBe("M 100 100 L 340 220");
    const straightArrows = computeStyledEdgeArrows(pts, "straight");
    expect(straightArrows.endArrow.x).toBe(340);
    expect(straightArrows.endArrow.y).toBe(220);
    expect(straightArrows.endArrow.angleDeg).toBeCloseTo(26.57, 1);
  });

  it("U9-1: buildSetEdgeRoutingStyleLayoutPatch preserves existing ports/waypoints/color and handles clear_routing_style", () => {
    const existing = PAGE_WITH_ANNOTATIONS.layout_overrides!.edges!.e1;
    const setPatch = buildSetEdgeRoutingStyleLayoutPatch("page_main", 2, "sha256:full", "e1", "straight", existing, "req-s");
    expect(setPatch.patch.patch_kind).toBe("layout");
    expect(setPatch.patch.operations).toEqual([
      {
        op: "set_edge_route",
        id: "e1",
        source_port: { side: "right", offset: 0.5 },
        target_port: { side: "left", offset: 0.5 },
        waypoints: [{ x: 180, y: 120 }],
        label_offset: { x: 4, y: -8 },
        color: "#0ea5e9",
        routing_style: "straight"
      }
    ]);

    const clearPatch = buildSetEdgeRoutingStyleLayoutPatch("page_main", 2, "sha256:full", "e1", null, existing, "req-c");
    expect(clearPatch.patch.operations[0]).toEqual({
      op: "set_edge_route",
      id: "e1",
      source_port: { side: "right", offset: 0.5 },
      target_port: { side: "left", offset: 0.5 },
      waypoints: [{ x: 180, y: 120 }],
      label_offset: { x: 4, y: -8 },
      color: "#0ea5e9",
      clear_routing_style: true
    });

    const dragWaypointsPatch = buildSetEdgeRouteLayoutPatch("page_main", 2, "sha256:full", "e1", [{ x: 204, y: 146 }], existing, "req-wp");
    expect(dragWaypointsPatch.patch.operations[0]).toMatchObject({
      op: "set_edge_route",
      id: "e1",
      waypoints: [{ x: 200, y: 150 }],
      routing_style: "bezier"
    });
  });

  it("U9-2: layoutResultToReactFlow maps routing_style and annotations (zIndex=150) and builds pin_annotation", () => {
    const doc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "d1", title: "D1" },
      pages: [PAGE_WITH_ANNOTATIONS]
    };
    const { nodes, edges } = layoutResultToReactFlow(doc, LAYOUT_U9);
    expect(edges[0]?.data).toMatchObject({ routingStyle: "bezier" });

    const ann = nodes.find((n) => n.id === "ann_1");
    expect(ann).toMatchObject({
      id: "ann_1",
      type: "awsAnnotation",
      zIndex: 150,
      position: { x: 520, y: 260 },
      width: 160,
      height: 72,
      data: { kind: "legend", lines: ["Line 1", "Line 2"], attach_to: "n1", parent: "vpc_1" }
    });

    const pinAnn = buildBatchPinLayoutPatch("page_main", 1, "sha256:full", [{ type: "annotation", id: "ann_1", x: 500.4, y: 240.6 }], "pin-ann");
    expect(pinAnn.patch.operations).toEqual([
      { op: "pin_annotation", id: "ann_1", position: { x: 500, y: 241 } }
    ]);
  });

  it("U9-3: distributes 3+ nodes/annotations evenly H/V, anchors ends, skips selected container children, and blocks overlaps", () => {
    // Only 2 items -> no-op
    expect(computeAlignLayoutOps(["n1", "n2"], LAYOUT_U9, "distribute_h", PAGE_WITH_ANNOTATIONS)).toEqual([]);

    // 3 siblings inside unselected sub_a:
    // n1: x=60, w=60 -> right 120; n2: x=180, w=80; n3: x=420, w=60 -> end 480
    // sumW = 200, span = 420 -> gap = (420 - 200) / 2 = 110 -> n2 at 120 + 110 = 230
    const opsH = computeAlignLayoutOps(["n1", "n2", "n3"], LAYOUT_U9, "distribute_h", PAGE_WITH_ANNOTATIONS);
    expect(opsH).toEqual([
      { op: "pin_node", id: "n1", position: { x: 60, y: 120 } },
      { op: "pin_node", id: "n2", position: { x: 230, y: 160 } },
      { op: "pin_node", id: "n3", position: { x: 420, y: 140 } }
    ]);
    const patchH = buildAlignLayoutPatch("page_main", 1, "sha256:full", ["n1", "n2", "n3"], LAYOUT_U9, "distribute_h", "req-dh", PAGE_WITH_ANNOTATIONS);
    expect(patchH?.patch.patch_kind).toBe("layout");
    expect(patchH?.patch.operations).toHaveLength(3);

    // 4 items (3 nodes + 1 annotation) distribute_v:
    // n1(y=120,h=60), n3(y=140,h=60), n2(y=160,h=60), ann_1(y=260,h=72 -> end 332)
    // Wait: n1(120..180), n3(140..200), n2(160..220), ann_1(260..332): sumH=252, span=212 -> gap=-13.3 (overlap -> blocked!)
    const blocked = computeAlignLayoutResult(["n1", "n2", "n3", "ann_1"], LAYOUT_U9, "distribute_v", PAGE_WITH_ANNOTATIONS);
    expect(blocked.operations).toEqual([]);
    expect(blocked.blockedReason).toContain("overlap");

    // Non-overlapping vertical layout for 4 items including annotation
    const spacedLayout: LayoutResult = {
      ...LAYOUT_U9,
      nodes: {
        n1: { body_rect: { x: 60, y: 100, w: 60, h: 40 }, label_rect: { x: 60, y: 144, w: 60, h: 16 }, label_lines: ["N1"] },
        n2: { body_rect: { x: 60, y: 160, w: 60, h: 40 }, label_rect: { x: 60, y: 204, w: 60, h: 16 }, label_lines: ["N2"] },
        n3: { body_rect: { x: 60, y: 290, w: 60, h: 40 }, label_rect: { x: 60, y: 334, w: 60, h: 16 }, label_lines: ["N3"] }
      },
      annotations: {
        ann_1: { id: "ann_1", kind: "note", parent: "vpc_1", attach_to: null, rect: { x: 60, y: 370, w: 120, h: 50 }, lines: ["A"], pinned: false }
      }
    };
    // span = 420 - 100 = 320, sumH = 170 -> gap = 150 / 3 = 50
    // positions: n1=100, n2=100+40+50=190, n3=190+40+50=280, ann_1=370 (gap between n3(280..320) and ann_1(370) is 50!)
    const opsV = computeAlignLayoutOps(["n1", "n2", "n3", "ann_1"], spacedLayout, "distribute_v");
    expect(opsV).toEqual([
      { op: "pin_node", id: "n1", position: { x: 60, y: 100 } },
      { op: "pin_node", id: "n2", position: { x: 60, y: 190 } },
      { op: "pin_node", id: "n3", position: { x: 60, y: 280 } },
      { op: "pin_annotation", id: "ann_1", position: { x: 60, y: 370 } }
    ]);

    // Selecting vpc_1 + its children sub_a, n1, n2, n3 leaves only top-level vpc_1 (< 3 items -> no-op)
    expect(computeAlignLayoutOps(["vpc_1", "sub_a", "n1", "n2", "n3"], LAYOUT_U9, "distribute_h", PAGE_WITH_ANNOTATIONS)).toEqual([]);

    // SelectionAlignBar disables Distribute H/V when selectedCount === 2 and enables when >= 3
    const onAlign = vi.fn();
    const { rerender } = render(React.createElement(SelectionAlignBar, { selectedCount: 2, onAlign }));
    expect((screen.getByTestId("align-distribute_h") as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByTestId("align-distribute_v") as HTMLButtonElement).disabled).toBe(true);
    rerender(React.createElement(SelectionAlignBar, { selectedCount: 3, onAlign }));
    const dh = screen.getByTestId("align-distribute_h") as HTMLButtonElement;
    const dv = screen.getByTestId("align-distribute_v") as HTMLButtonElement;
    expect(dh.disabled).toBe(false);
    expect(dv.disabled).toBe(false);
    fireEvent.click(dh);
    fireEvent.click(dv);
    expect(onAlign).toHaveBeenNthCalledWith(1, "distribute_h");
    expect(onAlign).toHaveBeenNthCalledWith(2, "distribute_v");
  });

  it("U9-4: artifactDownload & documentWriteApi forward minimal_bw/dark for SVG/PNG/ZIP while keeping drawio_multipage at aws_official", async () => {
    vi.stubGlobal("URL", { createObjectURL: vi.fn().mockReturnValue("blob:mock"), revokeObjectURL: vi.fn() });
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
    vi.spyOn(document.body, "appendChild");

    const exportArtifact = vi.fn().mockResolvedValue({
      api_version: "v1",
      format: "svg",
      mime_type: "image/svg+xml",
      fidelity: "lossless",
      warnings: [],
      content: { encoding: "utf-8", data: "<svg/>" }
    });
    const exportBundle = vi.fn().mockResolvedValue(new Blob(["zip"], { type: "application/zip" }));
    const stubApi = { exportArtifact, exportBundle } as unknown as DocumentApiPort;

    await execExportArtifact(stubApi, "doc_1", "svg", "dark", 1, "page_1", undefined, "minimal_bw");
    expect(exportArtifact).toHaveBeenNthCalledWith(1, "doc_1", "svg", {
      theme: "minimal_bw",
      scale: 1,
      pageId: "page_1"
    });

    await execExportArtifact(stubApi, "doc_1", "drawio_multipage", "dark", 1, undefined, undefined, "minimal_bw");
    expect(exportArtifact).toHaveBeenNthCalledWith(2, "doc_1", "drawio_multipage", {
      theme: "aws_official",
      scale: 1
    });

    await execExportBundle(stubApi, "doc_1", "png_zip", "light", 2, "dark");
    expect(exportBundle).toHaveBeenCalledWith("doc_1", {
      format: "png_zip",
      theme: "dark",
      scale: 2
    });

    // Wire serialization in documentWriteApi passes minimal_bw/dark/aws_official verbatim
    const requestJson = vi.fn().mockResolvedValue({
      api_version: "v1",
      format: "svg",
      mime_type: "image/svg+xml",
      fidelity: "lossless",
      warnings: [],
      content: { encoding: "utf-8", data: "<svg/>" }
    });
    const requestArrayBuffer = vi.fn().mockResolvedValue(new Uint8Array([1, 2]).buffer);
    const docApi = createDocumentApi({ requestJson, requestArrayBuffer, fetchIconDataUrl: vi.fn() });
    await docApi.exportArtifact("doc_1", "svg", { theme: "minimal_bw", scale: 1 });
    expect(JSON.parse(String(requestJson.mock.calls[0]?.[1]?.body))).toMatchObject({
      format: "svg",
      theme: "minimal_bw"
    });
    await docApi.exportBundle("doc_1", { format: "png_zip", theme: "dark", scale: 2 });
    expect(JSON.parse(String(requestArrayBuffer.mock.calls[0]?.[1]?.body))).toMatchObject({
      format: "png_zip",
      theme: "dark"
    });
    vi.unstubAllGlobals();
  });
});
