import React from "react";
import { createPortal } from "react-dom";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "../../api/client";
import type { ArchitectureDocument, ArchitecturePage, LayoutResult, TopologyEdge } from "../../api/types";
import { captureClipboardSnapshot } from "../../canvas/patches/clipboardAlign";
import { buildReverseEdgeTopologyPatch, buildUpdateEdgeTopologyPatch } from "../../canvas/patches/topologyPatchBuilder";
import { layoutResultToReactFlow } from "../../canvas/viewModel";
import { execApplyEdgePatch, execDuplicateFromSnapshot } from "../../hooks/actions/canvasMutationActions";
import { execRestoreVersion } from "../../hooks/actions/documentMutationActions";
import { AwsContainerNode } from "../canvas/nodes/AwsContainerNode";
import { AwsServiceNode } from "../canvas/nodes/AwsServiceNode";
import {
  CanvasInteractionContext,
  CanvasSelectionContext,
  DEFAULT_CANVAS_INTERACTION,
  DEFAULT_CANVAS_SELECTION
} from "../canvas/canvasContext";
import { OrthogonalRustEdge } from "../canvas/nodes/OrthogonalRustEdge";
import { EdgePropertiesForm } from "../inspector/EdgePropertiesForm";
import { PropertiesPanel } from "../inspector/PropertiesPanel";

let mockInternalNodes: Record<
  string,
  { dragging?: boolean; type?: string; width?: number; height?: number; internals?: { positionAbsolute: { x: number; y: number } } }
> = {};

vi.mock("@xyflow/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@xyflow/react")>();
  return {
    ...actual,
    useInternalNode: (id: string) => mockInternalNodes[id],
    EdgeLabelRenderer: ({ children }: { children: React.ReactNode }) =>
      createPortal(<div data-testid="edge-label-portal">{children}</div>, document.body)
  };
});

afterEach(() => {
  cleanup();
  mockInternalNodes = {};
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const SAMPLE_DOC: ArchitectureDocument = {
  schema_version: 1,
  document_revision: 3,
  meta: { id: "doc_dqa4", title: "DQA-4 Parity" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [
          {
            id: "region_1",
            kind: "region",
            label: "us-east-1 Production Boundary with Long Name",
            metadata: { description: "Primary AWS region boundary", complex_meta: { tier: 1 } }
          }
        ],
        nodes: [
          {
            id: "orch",
            kind: "service",
            label: "Incident Orchestrator Lambda",
            subtitle: "Python 3.12",
            parent: "region_1",
            metadata: { description: "Reads SSM & invokes Bedrock Converse API" }
          },
          {
            id: "ssm",
            kind: "service",
            label: "SSM Parameter Store",
            parent: "region_1",
            metadata: { description: { nested: "non-string" } as unknown }
          }
        ],
        edges: [
          {
            id: "e_ssm",
            from: "orch",
            to: "ssm",
            label: "GetParameter WithDecryption=true for runtime config",
            description: "Calls ssm:GetParameter with WithDecryption=true on SecureString",
            direction: "one_way",
            relation: "data_read",
            iac_dependency: true,
            simulation_action: { action_type: "read", query: "WithDecryption=true" }
          }
        ]
      },
      layout_overrides: {
        edges: {
          e_ssm: {
            source_port: { side: "right", offset: 0.5 },
            target_port: { side: "left", offset: 0.5 },
            waypoints: [{ x: 240, y: 140 }],
            label_offset: { x: 8, y: -10 },
            color: "#0ea5e9"
          }
        }
      }
    }
  ]
};

const SAMPLE_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 640, h: 360 },
  topology_fingerprint: "sha256:topo-dqa4",
  full_fingerprint: "sha256:full-dqa4",
  containers: {
    region_1: {
      outer_rect: { x: 20, y: 20, w: 560, h: 280 },
      header_rect: { x: 20, y: 20, w: 560, h: 32 },
      title_rect: { x: 60, y: 24, w: 280, h: 24 },
      content_rect: { x: 44, y: 76, w: 512, h: 200 }
    }
  },
  nodes: {
    orch: {
      body_rect: { x: 80, y: 112, w: 64, h: 64 },
      label_rect: { x: 56, y: 184, w: 112, h: 48 },
      label_lines: ["Incident Orchestrator", "Lambda"],
      subtitle_lines: ["Python 3.12"],
      label_position: "bottom"
    },
    ssm: {
      body_rect: { x: 360, y: 112, w: 64, h: 64 },
      label_rect: { x: 344, y: 184, w: 96, h: 32 },
      label_lines: ["SSM Parameter", "Store"],
      label_position: "bottom"
    }
  },
  edges: {
    e_ssm: {
      points: [
        { x: 144, y: 144 },
        { x: 240, y: 144 },
        { x: 240, y: 144 },
        { x: 360, y: 144 }
      ],
      label_rect: { x: 176, y: 112, w: 168, h: 32 },
      label_lines: ["GetParameter", "WithDecryption=true…"],
      label_truncated: true
    }
  }
};

describe("DQA-4 Parity: Rust Geometry, Edge.description, Inspector & Clipboard", () => {
  it("projects EdgeRoute.label_lines/label_truncated, Edge.description, NodeGeometry.label_rect, and ContainerGeometry.header_rect into ReactFlow view-model", () => {
    const { nodes, edges } = layoutResultToReactFlow(SAMPLE_DOC, SAMPLE_LAYOUT);
    const region = nodes.find((n) => n.id === "region_1");
    expect(region?.data).toMatchObject({
      headerHeight: 32,
      titleRect: { x: 60, y: 24, w: 280, h: 24 }
    });

    const orch = nodes.find((n) => n.id === "orch");
    expect(orch?.data).toMatchObject({
      bodyRect: { x: 80, y: 112, w: 64, h: 64 },
      labelRect: { x: 56, y: 184, w: 112, h: 48 },
      labelLines: ["Incident Orchestrator", "Lambda"],
      subtitleLines: ["Python 3.12"],
      labelPosition: "bottom"
    });

    expect(edges[0]?.data).toMatchObject({
      labelLines: ["GetParameter", "WithDecryption=true…"],
      labelTruncated: true,
      labelRect: { x: 176, y: 112, w: 168, h: 32 },
      description: "Calls ssm:GetParameter with WithDecryption=true on SecureString"
    });
  });

  it("OrthogonalRustEdge renders Rust label_lines inside exact label_rect chip, supports click/keyboard selection, and preserves drag fallback", () => {
    mockInternalNodes = {
      orch: { dragging: false, type: "awsService", width: 64, height: 64, internals: { positionAbsolute: { x: 80, y: 112 } } },
      ssm: { dragging: false, type: "awsService", width: 64, height: 64, internals: { positionAbsolute: { x: 360, y: 112 } } }
    };
    const onSelectEdge = vi.fn();

    const edgeProps = {
      id: "e_ssm",
      source: "orch",
      target: "ssm",
      sourceX: 144,
      sourceY: 144,
      targetX: 360,
      targetY: 144,
      sourcePosition: Position.Right,
      targetPosition: Position.Left,
      data: {
        points: SAMPLE_LAYOUT.edges.e_ssm.points,
        label: "GetParameter WithDecryption=true for runtime config",
        labelLines: ["GetParameter", "WithDecryption=true…"],
        labelTruncated: true,
        labelRect: { x: 176, y: 112, w: 168, h: 32 },
        description: "Calls ssm:GetParameter with WithDecryption=true on SecureString",
        direction: "one_way"
      }
    };

    const { container, rerender } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <CanvasSelectionContext.Provider value={{ ...DEFAULT_CANVAS_SELECTION, onSelectEdge }}>
            <svg>
              <OrthogonalRustEdge {...edgeProps} />
            </svg>
          </CanvasSelectionContext.Provider>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    const chip = document.querySelector("[data-edge-label='e_ssm']") as HTMLElement;
    expect(chip).toBeTruthy();
    expect(chip.getAttribute("data-label-truncated")).toBe("true");
    expect(chip.className).toContain("p2a-edge-chip");
    expect(chip.style.width).toBe("168px");
    expect(chip.style.height).toBe("32px");
    expect(chip.textContent).toContain("GetParameter");
    expect(chip.textContent).toContain("WithDecryption=true…");
    expect(chip.getAttribute("title")).toContain("Calls ssm:GetParameter");

    fireEvent.click(chip);
    expect(onSelectEdge).toHaveBeenCalledWith("e_ssm");
    fireEvent.keyDown(chip, { key: "Enter" });
    expect(onSelectEdge).toHaveBeenCalledTimes(2);

    // Drag fallback during endpoint drag, then back to Rust geometry on release.
    mockInternalNodes.orch = { ...mockInternalNodes.orch, dragging: true };
    rerender(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <CanvasSelectionContext.Provider value={{ ...DEFAULT_CANVAS_SELECTION, onSelectEdge }}>
            <svg>
              <OrthogonalRustEdge {...edgeProps} />
            </svg>
          </CanvasSelectionContext.Provider>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );
    expect(container.querySelector("[data-route-source]")?.getAttribute("data-route-source")).toBe("drag-fallback");
  });

  it("AwsServiceNode aligns icon & card modes to Rust label_rect/label_lines and AwsContainerNode locks header height", () => {
    render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <AwsContainerNode
            id="region_1"
            type="awsContainer"
            positionAbsoluteX={20}
            positionAbsoluteY={20}
            zIndex={1}
            isConnectable={false}
            dragging={false}
            selectable
            deletable
            draggable
            selected={false}
            data={{
              kind: "region",
              label: "us-east-1 Production Boundary with Long Name",
              headerHeight: 32,
              width: 560,
              height: 280,
              depth: 0,
              pinned: false
            }}
          />
          <AwsServiceNode
            id="orch"
            type="awsService"
            positionAbsoluteX={80}
            positionAbsoluteY={112}
            zIndex={100}
            isConnectable
            dragging={false}
            selectable
            deletable
            draggable
            selected={false}
            data={{
              kind: "service",
              label: "Incident Orchestrator Lambda",
              slug: "aws-lambda",
              bodyRect: { x: 80, y: 112, w: 64, h: 64 },
              labelRect: { x: 56, y: 184, w: 112, h: 48 },
              labelLines: ["Incident Orchestrator", "Lambda"],
              subtitleLines: ["Python 3.12"],
              labelPosition: "bottom",
              width: 64,
              height: 64,
              pinned: false,
              bottleneck: false
            }}
          />
          <AwsServiceNode
            id="card_node"
            type="awsService"
            positionAbsoluteX={200}
            positionAbsoluteY={112}
            zIndex={100}
            isConnectable
            dragging={false}
            selectable
            deletable
            draggable
            selected={false}
            data={{
              kind: "service",
              label: "Bedrock Converse",
              slug: "amazon-bedrock",
              bodyRect: { x: 200, y: 112, w: 168, h: 72 },
              labelRect: { x: 0, y: 0, w: 0, h: 0 },
              labelLines: ["Bedrock Converse"],
              subtitleLines: ["Claude"],
              width: 168,
              height: 72,
              pinned: false,
              bottleneck: false
            }}
          />
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    const hdr = document.querySelector("[data-header-height='32']") as HTMLElement;
    expect(hdr).toBeTruthy();
    expect(hdr.style.height).toBe("32px");
    expect(hdr.className).toContain("overflow-hidden");
    expect(hdr.className).toContain("p2a-ck-hdr");
    const box = hdr.parentElement as HTMLElement;
    expect(box).toBeTruthy();
    expect(box.className).toContain("p2a-ck");
    expect(box.className).toContain("p2a-ck-region");

    const iconLabelWrap = screen.getByTestId("node-label-orch").parentElement as HTMLElement;
    expect(iconLabelWrap.getAttribute("data-node-display-mode")).toBe("icon");
    expect(iconLabelWrap.style.left).toBe("-24px"); // 56 - 80
    expect(iconLabelWrap.style.top).toBe("72px"); // 184 - 112
    expect(iconLabelWrap.style.width).toBe("112px");
    expect(screen.getByTestId("node-label-orch").textContent).toContain("Incident Orchestrator");
    expect(screen.getByTestId("node-label-orch").textContent).toContain("Lambda");

    expect(document.querySelector("[data-node-display-mode='card']")).toBeTruthy();
    expect(screen.getByTestId("node-label-card_node").textContent).toBe("Bedrock Converse");
  });

  it("AwsContainerNode renders external_zone header with .p2a-ck wrapper, label, inline subtitle, and uppercase kind badge", () => {
    const { container } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <AwsContainerNode
            id="external_review"
            type="awsContainer"
            positionAbsoluteX={20}
            positionAbsoluteY={20}
            zIndex={1}
            isConnectable={false}
            dragging={false}
            selectable
            deletable
            draggable
            selected={false}
            data={{
              kind: "external_zone",
              label: "GitHub & Review",
              subtitle: "Human review control",
              headerHeight: 24,
              width: 408,
              height: 160,
              depth: 0,
              pinned: false
            }}
          />
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    const hdr = container.querySelector("[data-header-height='24']") as HTMLElement;
    expect(hdr).toBeTruthy();
    expect(hdr.style.height).toBe("24px");
    expect(hdr.className).toContain("p2a-ck-hdr");
    expect(hdr.className).toContain("items-center");
    expect(hdr.className).toContain("justify-between");
    expect(hdr.className).toContain("overflow-hidden");
    expect(hdr.getAttribute("title")).toBe("GitHub & Review (Human review control)");

    const box = hdr.parentElement as HTMLElement;
    expect(box).toBeTruthy();
    expect(box.className).toContain("p2a-ck");
    expect(box.className).toContain("p2a-ck-def");

    const labelEl = screen.getByTestId("container-label-external_review");
    const subtitleEl = screen.getByTestId("container-subtitle-external_review");
    const badgeEl = screen.getByTestId("container-kind-badge-external_review");

    expect(hdr.contains(labelEl)).toBe(true);
    expect(hdr.contains(subtitleEl)).toBe(true);
    expect(hdr.contains(badgeEl)).toBe(true);

    expect(labelEl.textContent).toBe("GitHub & Review");
    expect(labelEl.className).toContain("truncate");
    expect(labelEl.parentElement?.className).toContain("min-w-0");

    expect(subtitleEl.textContent).toBe("(Human review control)");
    expect(subtitleEl.className).toContain("truncate");

    expect(badgeEl.textContent).toBe("external zone");
    expect(badgeEl.className).toContain("uppercase");
    expect(badgeEl.parentElement?.className).toContain("shrink-0");
  });

  it("EdgePropertiesForm handles omitted/set/null-clear description, prevents duplicate blur+submit revisions, and enforces capability/byte caps", () => {
    const onUpdateEdge = vi.fn();
    const baseEdge: TopologyEdge = {
      id: "e_1",
      from: "orch",
      to: "ssm",
      label: "HTTP",
      direction: "one_way"
    };

    const { rerender } = render(
      <EdgePropertiesForm
        edge={baseEdge}
        busy={false}
        onUpdateEdge={onUpdateEdge}
        onReverseEdge={vi.fn()}
        onResetWaypoints={vi.fn()}
        onDeleteEdge={vi.fn()}
      />
    );

    const descInput = screen.getByTestId("edge-description-input") as HTMLTextAreaElement;
    // Blur & Submit on untouched empty description -> zero calls (no-op omitted).
    fireEvent.blur(descInput);
    fireEvent.submit(descInput.closest("form")!);
    expect(onUpdateEdge).not.toHaveBeenCalled();

    // Type description -> blur -> immediate Save submit -> emits ONCE!
    fireEvent.change(descInput, { target: { value: "Calls SSM SecureString" } });
    fireEvent.blur(descInput);
    fireEvent.submit(descInput.closest("form")!);
    expect(onUpdateEdge).toHaveBeenCalledTimes(1);
    expect(onUpdateEdge).toHaveBeenCalledWith("e_1", { description: "Calls SSM SecureString" });

    // Re-render with persisted description, then clear to whitespace -> emits { description: null }.
    onUpdateEdge.mockClear();
    rerender(
      <EdgePropertiesForm
        edge={{ ...baseEdge, description: "Calls SSM SecureString" }}
        busy={false}
        onUpdateEdge={onUpdateEdge}
        onReverseEdge={vi.fn()}
        onResetWaypoints={vi.fn()}
        onDeleteEdge={vi.fn()}
      />
    );
    fireEvent.change(descInput, { target: { value: "   " } });
    fireEvent.blur(descInput);
    expect(onUpdateEdge).toHaveBeenCalledTimes(1);
    expect(onUpdateEdge).toHaveBeenCalledWith("e_1", { description: null });

    // Oversized UTF-8 description shows limit error and blocks submit.
    onUpdateEdge.mockClear();
    rerender(
      <EdgePropertiesForm
        edge={baseEdge}
        busy={false}
        maxEdgeDescriptionBytes={10}
        onUpdateEdge={onUpdateEdge}
        onReverseEdge={vi.fn()}
        onResetWaypoints={vi.fn()}
        onDeleteEdge={vi.fn()}
      />
    );
    fireEvent.change(descInput, { target: { value: "0123456789abcdef" } });
    expect(screen.getByTestId("edge-description-limit-error")).toBeTruthy();
    fireEvent.submit(descInput.closest("form")!);
    expect(onUpdateEdge).not.toHaveBeenCalled();

    // Unsupported peer capability disables description input and omits description on Save.
    rerender(
      <EdgePropertiesForm
        edge={baseEdge}
        busy={false}
        edgeDescriptionSupported={false}
        onUpdateEdge={onUpdateEdge}
        onReverseEdge={vi.fn()}
        onResetWaypoints={vi.fn()}
        onDeleteEdge={vi.fn()}
      />
    );
    expect(descInput.disabled).toBe(true);
  });

  it("PropertiesPanel renders string metadata.description read-only and never renders [object Object] for non-string metadata.description", () => {
    const noop = vi.fn();
    const { rerender } = render(
      <PropertiesPanel
        document={SAMPLE_DOC}
        activePageId="page_main"
        selected={{ type: "node", id: "orch" }}
        busy={false}
        onClose={noop}
        onUpdateNode={noop}
        onUpdateContainer={noop}
        onDelete={noop}
      />
    );

    const descField = screen.getByTestId("metadata-description-input") as HTMLTextAreaElement;
    expect(descField.value).toBe("Reads SSM & invokes Bedrock Converse API");

    rerender(
      <PropertiesPanel
        document={SAMPLE_DOC}
        activePageId="page_main"
        selected={{ type: "node", id: "ssm" }}
        busy={false}
        onClose={noop}
        onUpdateNode={noop}
        onUpdateContainer={noop}
        onDelete={noop}
      />
    );
    expect(screen.queryByTestId("metadata-description-input")).toBeNull();
    expect(screen.getByTestId("metadata-description-nonstring")).toBeTruthy();
    expect(document.body.textContent).not.toContain("[object Object]");
  });

  it("clipboard snapshot & atomic duplicate preserve description, iac_dependency, and simulation_action across same-page, cross-page paste, and reverse", async () => {
    const page = SAMPLE_DOC.pages[0];
    const snap = captureClipboardSnapshot(new Set(["orch", "ssm"]), page, SAMPLE_LAYOUT);
    expect(snap?.edges[0]).toMatchObject({
      description: "Calls ssm:GetParameter with WithDecryption=true on SecureString",
      iac_dependency: true,
      simulation_action: { action_type: "read", query: "WithDecryption=true" }
    });

    const duplicateElementsAtomic = vi.fn().mockResolvedValue({
      document: SAMPLE_DOC,
      summary: { id: "doc_dqa4", title: "DQA-4 Parity", document_revision: 4, topology_fingerprint: "sha256:t", full_fingerprint: "sha256:f" },
      version: { version_id: "v4", document_revision: 4, actor: "web-user", summary: "Dup", created_at_epoch_secs: 1700000004 },
      validation: { issues: [] },
      topology_fingerprint: "sha256:t",
      full_fingerprint: "sha256:f",
      layouts: [SAMPLE_LAYOUT],
      duplicated_ids: [{ type: "node", id: "orch_copy" }, { type: "node", id: "ssm_copy" }],
      duplicated_edge_ids: ["e_ssm_copy"],
      id_map: { orch: "orch_copy", ssm: "ssm_copy" },
      fidelity_warnings: []
    });
    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    client.duplicateElementsAtomic = duplicateElementsAtomic;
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

    await execDuplicateFromSnapshot(
      ctx,
      { docId: "doc_dqa4", revision: 3, topoFp: "sha256:topo-dqa4", fullFp: "sha256:full-dqa4", pageId: "page_main", doc: SAMPLE_DOC, layout: SAMPLE_LAYOUT },
      snap!,
      1,
      false
    );
    const emptyPage: ArchitecturePage = { id: "page_2", name: "Page 2", topology: { containers: [], nodes: [], edges: [] } };
    await execDuplicateFromSnapshot(
      ctx,
      { docId: "doc_dqa4", revision: 3, topoFp: "sha256:topo-dqa4", fullFp: "sha256:full-dqa4", pageId: "page_2", doc: { ...SAMPLE_DOC, pages: [...SAMPLE_DOC.pages, emptyPage] }, layout: SAMPLE_LAYOUT },
      snap!,
      1,
      true
    );

    expect(duplicateElementsAtomic).toHaveBeenCalledTimes(2);
    for (const call of duplicateElementsAtomic.mock.calls) {
      expect(call[1].snapshot.edges[0]).toMatchObject({
        description: "Calls ssm:GetParameter with WithDecryption=true on SecureString",
        iac_dependency: true,
        simulation_action: { action_type: "read", query: "WithDecryption=true" }
      });
    }

    // Reverse patch only swaps from/to, preserving description, iac_dependency, and simulation_action server-side.
    const revPatch = buildReverseEdgeTopologyPatch("page_main", 3, "sha256:topo", { id: "e_ssm", from: "orch", to: "ssm" });
    expect(revPatch.patch.operations).toEqual([
      { op: "update_edge", id: "e_ssm", changes: { from: "ssm", to: "orch" } }
    ]);

    const descPatch = buildUpdateEdgeTopologyPatch("page_main", 3, "sha256:topo", "e_ssm", { description: "Updated desc" });
    expect(descPatch.patch.operations).toEqual([
      { op: "update_edge", id: "e_ssm", changes: { description: "Updated desc" } }
    ]);
  });

  it("description-only edit and version restore preserve Edge.description and layout pins", async () => {
    const applyTopologyPatch = vi.fn().mockResolvedValue({
      document: SAMPLE_DOC,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: { id: "doc_dqa4", title: "DQA-4 Parity", document_revision: 4, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-2" },
      version: { version_id: "v4", document_revision: 4, actor: "web-user", summary: "Updated edge", created_at_epoch_secs: 1700000004 },
      validation: { issues: [] },
      layouts: [SAMPLE_LAYOUT]
    });
    const restoreVersion = vi.fn().mockResolvedValue({
      document: SAMPLE_DOC,
      version: { version_id: "v5", document_revision: 5, actor: "web-user", summary: "Restored", created_at_epoch_secs: 1700000005 }
    });
    const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "tok");
    client.applyTopologyPatch = applyTopologyPatch;
    client.restoreVersion = restoreVersion;
    const applyLayoutPatch = vi.fn();
    client.applyLayoutPatch = applyLayoutPatch;

    const commitDocState = vi.fn();
    await execApplyEdgePatch(
      {
        api: client,
        commitDocState,
        setSelected: vi.fn(),
        setDocuments: vi.fn(),
        setVersions: vi.fn(),
        refreshDocLists: vi.fn().mockResolvedValue(undefined),
        loadDocument: vi.fn().mockResolvedValue(undefined),
        showInfo: vi.fn(),
        showError: vi.fn()
      },
      {
        docId: "doc_dqa4",
        revision: 3,
        topoFp: "sha256:topo-dqa4",
        fullFp: "sha256:full-dqa4",
        pageId: "page_main",
        doc: SAMPLE_DOC,
        layout: SAMPLE_LAYOUT
      },
      "e_ssm",
      () => ({ description: "Updated protocol note" }),
      "Updated"
    );

    expect(applyTopologyPatch).toHaveBeenCalledTimes(1);
    expect(applyLayoutPatch).not.toHaveBeenCalled();
    expect(applyTopologyPatch.mock.calls[0][1].patch.operations[0]).toEqual({
      op: "update_edge",
      id: "e_ssm",
      changes: { description: "Updated protocol note" }
    });

    const refreshAll = vi.fn().mockResolvedValue(undefined);
    await execRestoreVersion({
      api: client,
      versionId: "v3",
      cur: {
        docId: "doc_dqa4",
        revision: 4,
        topoFp: "sha256:topo-2",
        fullFp: "sha256:full-2",
        pageId: "page_main",
        doc: SAMPLE_DOC,
        layout: SAMPLE_LAYOUT
      },
      refreshAll,
      setBusy: vi.fn(),
      showInfo: vi.fn(),
      showError: vi.fn()
    });
    expect(restoreVersion).toHaveBeenCalledWith("doc_dqa4", "v3", 4);
    expect(refreshAll).toHaveBeenCalledWith("doc_dqa4");
  });
});
