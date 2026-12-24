import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "../../api/client";
import type { ArchitectureDocument, LayoutResult } from "../../api/types";
import { App } from "../../App";
import { execSetEdgeRoutingStyle, execSetEdgeWaypoints } from "../../hooks/actions/canvasMutationActions";
import { AnnotationPropertiesForm } from "../inspector/AnnotationPropertiesForm";
import { AwsAnnotationNode } from "../canvas/nodes/AwsAnnotationNode";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../canvas/canvasContext";
import { OrthogonalRustEdge } from "../canvas/nodes/OrthogonalRustEdge";
import { EdgePropertiesForm } from "../inspector/EdgePropertiesForm";
import { PropertiesPanel } from "../inspector/PropertiesPanel";
import { ExportDropdown } from "../toolbar/ExportDropdown";
import { ExportMenu } from "../toolbar/ExportMenu";

class MockResizeObserver {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", MockResizeObserver);
});

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const DOC_BASE: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "doc_u9", title: "U9 Canvas" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          { id: "alb", kind: "aws_service", label: "ALB", parent: "vpc_1" },
          { id: "ecs", kind: "aws_service", label: "ECS", parent: "vpc_1" }
        ],
        edges: [{ id: "e_1", from: "alb", to: "ecs", direction: "one_way", label: "HTTP" }],
        annotations: [
          { id: "note_1", kind: "note", text: "Check SG rules", attach_to: "alb", parent: "vpc_1" }
        ]
      },
      layout_overrides: {
        edges: {
          e_1: {
            waypoints: [{ x: 180, y: 120 }],
            color: "#0ea5e9",
            routing_style: "bezier"
          }
        }
      }
    }
  ]
};

const LAYOUT_BASE: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:topo-u9",
  full_fingerprint: "sha256:full-u9",
  containers: {
    vpc_1: { outer_rect: { x: 20, y: 20, w: 460, h: 280 }, header_rect: { x: 20, y: 20, w: 460, h: 28 }, content_rect: { x: 32, y: 56, w: 436, h: 232 } }
  },
  nodes: {
    alb: { body_rect: { x: 60, y: 90, w: 64, h: 64 }, label_rect: { x: 60, y: 158, w: 64, h: 16 }, label_lines: ["ALB"] },
    ecs: { body_rect: { x: 260, y: 90, w: 64, h: 64 }, label_rect: { x: 260, y: 158, w: 64, h: 16 }, label_lines: ["ECS"] }
  },
  edges: {
    e_1: {
      points: [{ x: 124, y: 122 }, { x: 192, y: 122 }, { x: 192, y: 150 }, { x: 260, y: 150 }],
      routing_style: "bezier"
    }
  },
  annotations: {
    note_1: {
      id: "note_1",
      kind: "note",
      parent: "vpc_1",
      attach_to: "alb",
      rect: { x: 300, y: 190, w: 160, h: 56 },
      lines: ["Check SG rules"],
      pinned: false
    }
  }
};

function makeStubClient(): LocalCanvasApiClient {
  const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "test-token");
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "listSessionModels").mockResolvedValue([]);
  vi.spyOn(client, "listChatMessages").mockResolvedValue([]);
  vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
    api_version: "1",
    container_allowed_parents: {},
    services: [],
    quick_connect_slugs: [],
    builtin_containers: []
  });
  vi.spyOn(client, "searchCatalog").mockResolvedValue({ api_version: "1", asset_mode: "metadata-only", results: [] });
  vi.spyOn(client, "listDocuments").mockResolvedValue([
    { id: "doc_u9", title: "U9 Canvas", document_revision: 1, topology_fingerprint: "sha256:topo-u9", full_fingerprint: "sha256:full-u9" }
  ]);
  vi.spyOn(client, "getLayout").mockResolvedValue({
    api_version: "1",
    document_revision: 1,
    topology_fingerprint: "sha256:topo-u9",
    full_fingerprint: "sha256:full-u9",
    document: DOC_BASE,
    validation: { issues: [] },
    layouts: [LAYOUT_BASE]
  });
  vi.spyOn(client, "listVersions").mockResolvedValue([]);
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({ api_version: "1", schema_version: 1, proposals: [] });
  return client;
}

describe("Wave U9-1, U9-2, U9-4 Components & App Integration", () => {
  it("U9-1: EdgePropertiesForm selects routing_style and execSetEdgeRoutingStyle sends pure LayoutPatch only", async () => {
    const onUpdateEdge = vi.fn();
    const onUpdateEdgeRouting = vi.fn();
    render(
      <EdgePropertiesForm
        edge={DOC_BASE.pages[0].topology.edges[0]}
        routingStyle={null}
        busy={false}
        onUpdateEdge={onUpdateEdge}
        onUpdateEdgeRouting={onUpdateEdgeRouting}
        onReverseEdge={vi.fn()}
        onResetWaypoints={vi.fn()}
        onDeleteEdge={vi.fn()}
      />
    );
    const select = screen.getByTestId("edge-routing-style-select") as HTMLSelectElement;
    fireEvent.change(select, { target: { value: "bezier" } });
    expect(onUpdateEdgeRouting).toHaveBeenCalledWith("e_1", "bezier");
    expect(onUpdateEdge).not.toHaveBeenCalled();

    fireEvent.change(select, { target: { value: "" } });
    expect(onUpdateEdgeRouting).toHaveBeenCalledWith("e_1", null);

    // Wire execution emits applyLayoutPatch ONLY (zero applyTopologyPatch) and preserves waypoints/color/routing_style
    const client = makeStubClient();
    const applyLayoutPatch = vi.fn().mockResolvedValue({
      document: DOC_BASE,
      topology_fingerprint: "sha256:topo-u9",
      full_fingerprint: "sha256:full-u9-2",
      summary: { id: "doc_u9", title: "U9 Canvas", document_revision: 2, topology_fingerprint: "sha256:topo-u9", full_fingerprint: "sha256:full-u9-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Route style", created_at_epoch_secs: 10 },
      layouts: [LAYOUT_BASE]
    });
    const applyTopologyPatch = vi.fn();
    client.applyLayoutPatch = applyLayoutPatch;
    client.applyTopologyPatch = applyTopologyPatch;
    const ctx = {
      api: client,
      commitDocState: vi.fn(),
      setSelected: vi.fn(),
      setDocuments: vi.fn(),
      setVersions: vi.fn(),
      refreshDocLists: vi.fn().mockResolvedValue(undefined),
      loadDocument: vi.fn().mockResolvedValue(undefined),
      showInfo: vi.fn(),
      showError: vi.fn()
    };
    const snap = {
      docId: "doc_u9",
      revision: 1,
      topoFp: "sha256:topo-u9",
      fullFp: "sha256:full-u9",
      pageId: "page_main",
      doc: DOC_BASE,
      layout: LAYOUT_BASE
    };

    await execSetEdgeRoutingStyle(ctx, snap, "e_1", "straight");
    expect(applyTopologyPatch).not.toHaveBeenCalled();
    expect(applyLayoutPatch.mock.calls[0][1].patch.operations[0]).toEqual({
      op: "set_edge_route",
      id: "e_1",
      waypoints: [{ x: 180, y: 120 }],
      color: "#0ea5e9",
      routing_style: "straight"
    });

    await execSetEdgeWaypoints(ctx, snap, "e_1", [{ x: 200, y: 140 }]);
    expect(applyLayoutPatch.mock.calls[1][1].patch.operations[0]).toEqual({
      op: "set_edge_route",
      id: "e_1",
      waypoints: [{ x: 200, y: 140 }],
      color: "#0ea5e9",
      routing_style: "bezier"
    });
  });

  it("U9-1: OrthogonalRustEdge renders bezier curve from routingStyle", () => {
    const { container } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light", onSetEdgeWaypoints: vi.fn() }}>
          <svg>
            <OrthogonalRustEdge
              id="e_1"
              source="alb"
              target="ecs"
              sourceX={124}
              sourceY={122}
              targetX={260}
              targetY={150}
              sourcePosition={Position.Right}
              targetPosition={Position.Left}
              data={{
                points: LAYOUT_BASE.edges.e_1.points,
                routingStyle: "bezier",
                direction: "one_way"
              }}
            />
          </svg>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );
    const group = container.querySelector("[data-routing-style='bezier']");
    expect(group).toBeTruthy();
    const dAttr = container.querySelector("path.react-flow__edge-path")?.getAttribute("d") ?? "";
    expect(dAttr).toContain(" C ");
  });

  it("U9-2: AwsAnnotationNode renders note/callout/legend distinctly across themes and AnnotationPropertiesForm edits & deletes", async () => {
    const onUpdateAnnotationText = vi.fn();
    const { rerender } = render(
      <CanvasInteractionContext.Provider
        value={{
          ...DEFAULT_CANVAS_INTERACTION,
          theme: "light",
          resolvedTheme: "light",
          inlineRename: {
            busy: false,
            disabled: false,
            onRenameNode: vi.fn(),
            onRenameContainer: vi.fn(),
            onRenameEdge: vi.fn(),
            onUpdateAnnotationText
          }
        }}
      >
          <AwsAnnotationNode
            id="ann_1"
            type="awsAnnotation"
            positionAbsoluteX={10}
            positionAbsoluteY={10}
            zIndex={150}
            isConnectable={false}
            dragging={false}
            selectable
            deletable
            draggable
            selected={false}
            data={{ kind: "legend", text: "A\nB", lines: ["A", "B"], attach_to: "alb", pinned: false, width: 180, height: 64 }}
          />
          <AwsAnnotationNode
            id="ann_2"
            type="awsAnnotation"
            positionAbsoluteX={200}
            positionAbsoluteY={10}
            zIndex={150}
            isConnectable={false}
            dragging={false}
            selectable
            deletable
            draggable
            selected
            data={{ kind: "callout", text: "Security boundary", lines: ["Security boundary"], pinned: false, width: 180, height: 52 }}
          />
      </CanvasInteractionContext.Provider>
    );
    const legendEl = screen.getByTestId("annotation-node-ann_1");
    expect(legendEl.getAttribute("data-annotation-kind")).toBe("legend");
    expect(legendEl.textContent).toContain("LEGEND");
    expect(screen.getByTestId("annotation-attach-ann_1").textContent).toContain("alb");

    const calloutEl = screen.getByTestId("annotation-node-ann_2");
    expect(calloutEl.getAttribute("data-annotation-kind")).toBe("callout");
    expect(calloutEl.textContent).toContain("CALLOUT");
    expect(calloutEl.className).toContain("outline-amber-500");

    // Inline double-click edit on Legend updates text
    fireEvent.doubleClick(legendEl);
    const inlineInput = screen.getByTestId("annotation-inline-input-ann_1") as HTMLTextAreaElement;
    fireEvent.change(inlineInput, { target: { value: "Line 1\nLine 2" } });
    fireEvent.blur(inlineInput);
    expect(onUpdateAnnotationText).toHaveBeenCalledWith("ann_1", "Line 1\nLine 2");

    // Dark theme renders cleanly too
    rerender(
      <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "dark", resolvedTheme: "dark" }}>
        <AwsAnnotationNode
          id="ann_1"
          type="awsAnnotation"
          positionAbsoluteX={10}
          positionAbsoluteY={10}
          zIndex={150}
          isConnectable={false}
          dragging={false}
          selectable
          deletable
          draggable
          selected={false}
          data={{ kind: "note", text: "Sticky", lines: ["Sticky"], pinned: false, width: 160, height: 48 }}
        />
      </CanvasInteractionContext.Provider>
    );
    expect(screen.getByTestId("annotation-node-ann_1").className).toContain("bg-amber-950");

    // AnnotationPropertiesForm & PropertiesPanel lazy integration
    const onUpdateAnn = vi.fn();
    const onDeleteAnn = vi.fn();
    render(
      <AnnotationPropertiesForm
        annotation={DOC_BASE.pages[0].topology.annotations![0]}
        containers={DOC_BASE.pages[0].topology.containers}
        nodes={DOC_BASE.pages[0].topology.nodes}
        edges={DOC_BASE.pages[0].topology.edges}
        busy={false}
        onUpdateAnnotation={onUpdateAnn}
        onDeleteAnnotation={onDeleteAnn}
      />
    );
    fireEvent.change(screen.getByTestId("annotation-kind-select"), { target: { value: "callout" } });
    expect(onUpdateAnn).toHaveBeenCalledWith("note_1", { kind: "callout" });
    fireEvent.click(screen.getByTestId("annotation-legend-preset-btn"));
    expect(onUpdateAnn).toHaveBeenCalledWith("note_1", expect.objectContaining({ kind: "legend" }));
    fireEvent.change(screen.getByTestId("annotation-attach-select"), { target: { value: "e_1" } });
    expect(onUpdateAnn).toHaveBeenCalledWith("note_1", { attach_to: "e_1" });
    fireEvent.click(screen.getByTestId("annotation-delete-btn"));
    expect(onDeleteAnn).toHaveBeenCalledWith("note_1");

    // PropertiesPanel opens AnnotationPropertiesForm when selected.type === "annotation"
    cleanup();
    render(
      <PropertiesPanel
        document={DOC_BASE}
        activePageId="page_main"
        selected={{ type: "annotation", id: "note_1" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={vi.fn()}
        onUpdateContainer={vi.fn()}
        onUpdateAnnotation={onUpdateAnn}
        onDelete={vi.fn()}
      />
    );
    expect(await screen.findByTestId("annotation-text-input")).toBeTruthy();
  });

  it("U9-2: App dock quick-add Legend emits TopologyPatch add_annotation and selects it", async () => {
    const client = makeStubClient();
    const docWithLegend: ArchitectureDocument = {
      ...DOC_BASE,
      document_revision: 2,
      pages: [
        {
          ...DOC_BASE.pages[0],
          topology: {
            ...DOC_BASE.pages[0].topology,
            annotations: [
              ...(DOC_BASE.pages[0].topology.annotations ?? []),
              { id: "legend_1", kind: "legend", text: "LEGEND\nVPC" }
            ]
          }
        }
      ]
    };
    const layoutWithLegend: LayoutResult = {
      ...LAYOUT_BASE,
      annotations: {
        ...LAYOUT_BASE.annotations,
        legend_1: { id: "legend_1", kind: "legend", parent: null, attach_to: null, rect: { x: 400, y: 260, w: 200, h: 80 }, lines: ["LEGEND", "VPC"], pinned: false }
      }
    };
    const topoSpy = vi.spyOn(client, "applyTopologyPatch").mockResolvedValue({
      document: docWithLegend,
      topology_fingerprint: "sha256:topo-u9-2",
      full_fingerprint: "sha256:full-u9-2",
      summary: { id: "doc_u9", title: "U9 Canvas", document_revision: 2, topology_fingerprint: "sha256:topo-u9-2", full_fingerprint: "sha256:full-u9-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Add legend", created_at_epoch_secs: 20 },
      validation: { issues: [] },
      layouts: [layoutWithLegend]
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("dock-add-annotation"));
    fireEvent.click(await screen.findByTestId("add-annotation-legend"));

    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(1));
    expect(topoSpy.mock.calls[0][1].patch.operations[0]).toMatchObject({
      op: "add_annotation",
      annotation: { id: "legend_1", kind: "legend" }
    });
    expect(await screen.findByTestId("annotation-node-legend_1")).toBeTruthy();
    const inspector = await screen.findByLabelText("Properties Inspector Drawer");
    expect(await within(inspector).findByTestId("annotation-kind-select")).toBeTruthy();
  });

  it("U9-4: ExportDropdown & ExportMenu select Print B&W without closing menu, apply only to SVG/PNG/ZIP, and never touch localStorage", async () => {
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);

    const onExport = vi.fn();
    const onExportBundle = vi.fn();
    const onClose = vi.fn();
    render(<ExportDropdown pageCount={2} onClose={onClose} onExport={onExport} onExportBundle={onExportBundle} />);

    expect(screen.getByTestId("export-theme-selector")).toBeTruthy();
    const bwPill = screen.getByTestId("export-theme-pill-minimal_bw");
    fireEvent.click(bwPill);
    expect(onClose).not.toHaveBeenCalled();
    expect(bwPill.getAttribute("aria-checked")).toBe("true");

    fireEvent.click(screen.getByRole("button", { name: "Download SVG" }));
    expect(onExport).toHaveBeenCalledWith("svg", undefined, undefined, "minimal_bw");

    fireEvent.click(screen.getByRole("button", { name: "Draw.io (All Pages)" }));
    expect(onExport).toHaveBeenLastCalledWith("drawio_multipage");

    fireEvent.click(screen.getByRole("button", { name: "SVG Bundle (ZIP)" }));
    expect(onExportBundle).toHaveBeenCalledWith("svg_zip", undefined, "minimal_bw");

    // ExportMenu remembers selected theme across close & reopen
    cleanup();
    const menuExport = vi.fn();
    const { rerender } = render(
      <ExportMenu disabled={false} open pageCount={1} onToggle={vi.fn()} onClose={vi.fn()} onExport={menuExport} />
    );
    fireEvent.click(await screen.findByTestId("export-theme-pill-dark"));
    rerender(<ExportMenu disabled={false} open={false} pageCount={1} onToggle={vi.fn()} onClose={vi.fn()} onExport={menuExport} />);
    rerender(<ExportMenu disabled={false} open pageCount={1} onToggle={vi.fn()} onClose={vi.fn()} onExport={menuExport} />);
    expect((await screen.findByTestId("export-theme-pill-dark")).getAttribute("aria-checked")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: "Download PNG (2x HD)" }));
    expect(menuExport).toHaveBeenCalledWith("png", 2, undefined, "dark");

    expect(storageSpy.getItem).not.toHaveBeenCalled();
    expect(storageSpy.setItem).not.toHaveBeenCalled();
  });
});
