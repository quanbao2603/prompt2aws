import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DocumentApiPort, GovernanceApiPort, WorkbenchApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  ArchitectureReviewBundle,
  LayoutResult,
  PricingReport,
  SimulationRun
} from "../../api/types";
import {
  buildContainerBoxes,
  computeMultiReparentMoves,
  computeNudgeDelta,
  isEditableKeyTarget,
  resolveContainerDisplayName
} from "../../canvas/viewportInteraction";
import { AwsAnnotationNode } from "../canvas/nodes/AwsAnnotationNode";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../canvas/canvasContext";
import { ArchitectureCanvas } from "../canvas/ArchitectureCanvas";
import { FindingsWorkbenchView } from "../governance/FindingsView";
import { OutlinePanel } from "../shell/OutlinePanel";
import { PropertiesPanel } from "../inspector/PropertiesPanel";
import { PricingWorkbenchView } from "../workbench/pricing/PricingView";
import { SimulationWorkbenchView } from "../workbench/simulation/SimulationView";

vi.mock("@xyflow/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@xyflow/react")>();
  return {
    ...actual,
    NodeResizer: (props: {
      isVisible?: boolean;
      onResizeEnd?: (ev: unknown, p: { x: number; y: number; width: number; height: number }) => void;
    }) =>
      props.isVisible ? (
        <button
          type="button"
          data-testid="mock-node-resizer-trigger"
          onClick={() => props.onResizeEnd?.({}, { x: 120, y: 80, width: 220, height: 110 })}
        >
          Resize
        </button>
      ) : null
  };
});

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
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const DOC_WP1: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 4,
  meta: { id: "doc_wp1", title: "W-P1 Workbench Doc" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Core VPC" }],
        nodes: [
          {
            id: "alb",
            kind: "aws_service",
            label: "Public ALB",
            parent: "vpc_1",
            metadata: { owner: "net", description: "Ingress LB" }
          },
          {
            id: "ssm",
            kind: "aws_service",
            label: "SSM Config",
            parent: "vpc_1",
            metadata: { description: { structured: true } as unknown }
          }
        ],
        edges: [{ id: "e_1", from: "alb", to: "ssm", direction: "one_way", label: "read" }],
        annotations: [{ id: "ann_1", kind: "note", text: "Check WAF", attach_to: "alb", parent: "vpc_1" }]
      }
    }
  ]
};

const LAYOUT_WP1: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:topo-wp1",
  full_fingerprint: "sha256:full-wp1",
  containers: {
    vpc_1: {
      outer_rect: { x: 10, y: 10, w: 480, h: 300 },
      header_rect: { x: 10, y: 10, w: 480, h: 28 },
      content_rect: { x: 20, y: 44, w: 460, h: 256 }
    }
  },
  nodes: {
    alb: { body_rect: { x: 80, y: 100, w: 64, h: 64 }, label_rect: { x: 80, y: 168, w: 64, h: 16 }, label_lines: ["Public ALB"] },
    ssm: { body_rect: { x: 260, y: 100, w: 64, h: 64 }, label_rect: { x: 260, y: 168, w: 64, h: 16 }, label_lines: ["SSM Config"] }
  },
  edges: {
    e_1: { points: [{ x: 144, y: 132 }, { x: 260, y: 132 }] }
  },
  annotations: {
    ann_1: { id: "ann_1", kind: "note", parent: "vpc_1", attach_to: "alb", rect: { x: 340, y: 180, w: 150, h: 60 }, lines: ["Check WAF"], pinned: false }
  }
};

describe("W-P1 frontend unit & component tests", () => {
  it("AwsAnnotationNode exposes NodeResizer when selected + callback and resolves attachLabel", () => {
    const onResize = vi.fn();
    const { rerender } = render(
      <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, onResizeAnnotation: onResize }}>
        <AwsAnnotationNode
          id="ann_1"
          type="awsAnnotation"
          positionAbsoluteX={0}
          positionAbsoluteY={0}
          zIndex={1}
          isConnectable={false}
          dragging={false}
          selectable
          deletable
          draggable
          selected
          data={{ kind: "note", text: "Check WAF", lines: ["Check WAF"], pinned: false, width: 150, height: 60, attach_to: "alb", attachLabel: "Public ALB" }}
        />
      </CanvasInteractionContext.Provider>
    );

    expect(screen.getByTestId("annotation-attach-ann_1").textContent).toContain("Public ALB");
    fireEvent.click(screen.getByTestId("mock-node-resizer-trigger"));
    expect(onResize).toHaveBeenCalledWith("ann_1", 120, 80, 220, 110);

    rerender(
      <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, onResizeAnnotation: onResize }}>
        <AwsAnnotationNode
          id="ann_1"
          type="awsAnnotation"
          positionAbsoluteX={0}
          positionAbsoluteY={0}
          zIndex={1}
          isConnectable={false}
          dragging={false}
          selectable
          deletable
          draggable
          selected={false}
          data={{ kind: "note", text: "Check WAF", lines: ["Check WAF"], pinned: false, width: 150, height: 60 }}
        />
      </CanvasInteractionContext.Provider>
    );
    expect(screen.queryByTestId("mock-node-resizer-trigger")).toBeNull();
  });

  it("PropertiesPanel edits metadata.description cleanly and protects non-string descriptions", () => {
    const onUpdateNode = vi.fn();
    const { rerender } = render(
      <PropertiesPanel
        document={DOC_WP1}
        activePageId="page_main"
        selected={{ type: "node", id: "alb" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );

    const descInput = screen.getByTestId("metadata-description-input") as HTMLTextAreaElement;
    expect(descInput.value).toBe("Ingress LB");
    fireEvent.change(descInput, { target: { value: "  Updated ALB ingress  " } });
    fireEvent.blur(descInput);
    expect(onUpdateNode).toHaveBeenCalledWith("alb", expect.objectContaining({ metadata: { owner: "net", description: "Updated ALB ingress" } }));

    rerender(
      <PropertiesPanel
        document={DOC_WP1}
        activePageId="page_main"
        selected={{ type: "node", id: "ssm" }}
        busy={false}
        onClose={vi.fn()}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={vi.fn()}
        onDelete={vi.fn()}
      />
    );
    expect(screen.queryByTestId("metadata-description-input")).toBeNull();
    expect(screen.getByTestId("metadata-description-nonstring").textContent).toContain("read-only");
  });

  it("OutlinePanel filters hierarchical tree and focuses element center on click", () => {
    const onSelect = vi.fn();
    const onFocusPoint = vi.fn();
    render(
      <OutlinePanel
        page={DOC_WP1.pages[0]}
        layout={LAYOUT_WP1}
        selected={null}
        onSelect={onSelect}
        onFocusPoint={onFocusPoint}
      />
    );

    fireEvent.change(screen.getByTestId("outline-search-input"), { target: { value: "Public" } });
    const albBtn = screen.getByTestId("outline-node-alb");
    expect(screen.queryByTestId("outline-node-ssm")).toBeNull();
    fireEvent.click(albBtn);
    expect(onSelect).toHaveBeenCalledWith({ type: "node", id: "alb" });
    expect(onFocusPoint).toHaveBeenCalledWith(112, 132);
  });

  it("FindingsView renders filter chips, HCL diagnostics, and offline BudgetEstimateBanner", async () => {
    const bundle: ArchitectureReviewBundle = {
      review: {
        engine_version: "1.0",
        ruleset_version: "aws-wa-guardrails/1.1",
        ruleset_hash: "sha256:r",
        document_id: "doc_wp1",
        document_revision: 4,
        topology_fingerprint: "sha256:topo-wp1",
        strict_guardrails: false,
        guardrail_passed: false,
        summary: { total_findings: 2, open_count: 2, unknown_count: 0, waived_count: 0, expired_waivers_count: 0, not_applicable_count: 0, blocking_guardrails: 1, by_severity: { high: 1, low: 1 }, by_pillar: { security: 1, cost_optimization: 1 } },
        findings: [
          { finding_id: "f_sec", rule_id: "SEC-1", pillar: "security", severity: "high", status: "open", affected_ids: ["alb"], title: "Enable WAF", rationale: "Protect ALB", evidence: [], remediation: [{ step: "Attach WAF", iac_hint: "aws_wafv2" }], confidence: "high", source_fingerprint: "fp", rule_version: "1.1", autofix_available: true },
          { finding_id: "f_cost", rule_id: "COST-1", pillar: "cost_optimization", severity: "low", status: "waived", affected_ids: ["ssm"], title: "Review tier", rationale: "Cost", evidence: [], remediation: [{ step: "Check", iac_hint: "tier" }], confidence: "low", source_fingerprint: "fp", rule_version: "1.1", autofix_available: false }
        ]
      },
      pricing: {
        engine_version: "1.0", price_source: "catalog", effective_date: "2026-12-01", ttl_days: 30, confidence: "medium", currency: "USD", region: "us-east-1", document_id: "doc_wp1", document_revision: 4, topology_fingerprint: "sha256:topo-wp1",
        line_items: [], totals_by_container: {}, total_monthly_usd_min: 10, total_monthly_usd_est: 25, total_monthly_usd_max: 40, unpriced_node_ids: []
      },
      markdown_report: "# Report",
      budget_evaluation: {
        effective_monthly_budget_usd: 20,
        estimated_monthly_usd: 25,
        estimate_status: "complete",
        budget_evaluation: "exceeded",
        monthly_budget_estimate_enforced: true,
        monthly_budget_enforced: false
      }
    };
    const api: GovernanceApiPort = {
      getReview: vi.fn().mockResolvedValue({ document_id: "doc_wp1", document_revision: 4, bundle }),
      previewFindingAutofix: vi.fn(),
      validateIac: vi.fn().mockResolvedValue({
        document_id: "doc_wp1",
        files_validated: 1,
        report: { valid: false, mode: "offline", files_hashes: {}, block_count: 0, resource_addresses: [], diagnostics: [{ severity: "error", file: "main.tf", line: 1, code: "HCL_ERR_1", message: "Missing CIDR block" }] }
      }),
      compareDrift: vi.fn(),
      listWorkspaceIacFiles: vi.fn(),
      compareDriftPath: vi.fn(),
      applyDriftSync: vi.fn(),
      previewDriftToDiagram: vi.fn(),
      listWorkspaceWaivers: vi.fn().mockResolvedValue({ configured: false, default_waivers_file: null, file_exists: false, waivers: [] }),
      createWorkspaceWaiver: vi.fn(),
      updateWorkspaceWaiver: vi.fn(),
      deleteWorkspaceWaiver: vi.fn(),
      importIacPreview: vi.fn()
    };

    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_wp1"
        docRevision={4}
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    expect(await screen.findByTestId("budget-estimate-banner")).toBeTruthy();
    expect(screen.getByTestId("budget-estimate-banner").textContent).toContain("Offline Estimate Threshold");
    expect(screen.queryByText(/AWS account spend limit/i)).toBeNull();
    expect(screen.getByTestId("hcl-diagnostics-list").textContent).toContain("HCL_ERR_1");

    fireEvent.change(screen.getByTestId("findings-filter-severity"), { target: { value: "high" } });
    expect(screen.getByText("Enable WAF")).toBeTruthy();
    expect(screen.queryByText("Review tier")).toBeNull();
  });

  it("PricingView batches Save All Pricing Edits into 1 topology patch, exports CSV, and shows BudgetEstimateBanner", async () => {
    const createObjectUrlSpy = vi.fn().mockReturnValue("blob:csv");
    vi.stubGlobal("URL", { ...URL, createObjectURL: createObjectUrlSpy, revokeObjectURL: vi.fn() });
    const clickSpy = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);

    const report: PricingReport = {
      engine_version: "1.0", price_source: "catalog", effective_date: "2026-12-01", ttl_days: 30, confidence: "medium", currency: "USD", region: "us-east-1", document_id: "doc_wp1", document_revision: 4, topology_fingerprint: "sha256:topo-wp1",
      line_items: [
        { node_id: "alb", label: "Public ALB", service_key: "alb", sku: "alb.std", quantity: 1, unit_monthly_usd: 20, monthly_usd_min: 18, monthly_usd_est: 20, monthly_usd_max: 24, assumption: "baseline" },
        { node_id: "ssm", label: "SSM Config", service_key: "ssm", sku: "std", quantity: 1, unit_monthly_usd: 5, monthly_usd_min: 4, monthly_usd_est: 5, monthly_usd_max: 6, assumption: "baseline" }
      ],
      totals_by_container: {}, total_monthly_usd_min: 20, total_monthly_usd_est: 25, total_monthly_usd_max: 30, unpriced_node_ids: [],
      budget_evaluation: { effective_monthly_budget_usd: 100, estimated_monthly_usd: 25, estimate_status: "complete", budget_evaluation: "under_limit", monthly_budget_estimate_enforced: true, monthly_budget_enforced: false }
    };
    const applyPatch = vi.fn().mockResolvedValue({ document: DOC_WP1, topology_fingerprint: "sha256:t2", full_fingerprint: "sha256:f2" });
    const api: WorkbenchApiPort & Pick<DocumentApiPort, "applyTopologyPatch"> = {
      getTerraformBundle: vi.fn(),
      getIacBundle: vi.fn(),
      downloadIacBundleZip: vi.fn(),
      getPricingReport: vi.fn().mockResolvedValue(report),
      estimatePricingWhatIf: vi.fn(),
      runSimulation: vi.fn(),
      getDiscoveryTargets: vi.fn(),
      runDiscoveryPreview: vi.fn(),
      startAwsSso: vi.fn(),
      pollAwsSso: vi.fn(),
      listAwsSsoRoles: vi.fn(),
      assumeAwsSsoRole: vi.fn(),
      clearAwsSsoSession: vi.fn(),
      listMcpProposals: vi.fn(),
      previewMcpProposal: vi.fn(),
      decideMcpProposal: vi.fn(),
      applyTopologyPatch: applyPatch
    };

    render(<PricingWorkbenchView api={api} docId="doc_wp1" activePageId="page_main" document={DOC_WP1} />);
    await waitFor(() => expect(screen.getByTestId("pricing-qty-alb")).toBeTruthy());

    fireEvent.change(screen.getByTestId("pricing-qty-alb"), { target: { value: "2" } });
    fireEvent.change(screen.getByTestId("pricing-qty-ssm"), { target: { value: "3" } });
    fireEvent.click(screen.getByTestId("pricing-save-all-btn"));
    await waitFor(() => expect(applyPatch).toHaveBeenCalledTimes(1));
    expect(applyPatch.mock.calls[0][1].patch.operations).toHaveLength(2);

    fireEvent.click(screen.getByTestId("pricing-export-csv-btn"));
    expect(createObjectUrlSpy).toHaveBeenCalledTimes(1);
    expect(clickSpy).toHaveBeenCalledTimes(1);
  });

  it("SimulationView renders per-node stats and traces table", async () => {
    const run: SimulationRun = {
      run_id: "sim_1",
      document_id: "doc_wp1",
      document_revision: 4,
      mode: "normal",
      status: "completed",
      started_at: "2026-12-14T10:00:00Z",
      metrics: { completed_requests: 50, errors: 1, p95_latency_ms: 42, bottleneck_node_ids: ["alb"] },
      traces: [
        { request_id: 1, node_id: "alb", hop: 1, outcome: "ok", latency_ms: 15 },
        { request_id: 1, node_id: "ssm", hop: 2, outcome: "error", latency_ms: 42 }
      ],
      errors: []
    };
    const api: WorkbenchApiPort = {
      getTerraformBundle: vi.fn(),
      getIacBundle: vi.fn(),
      downloadIacBundleZip: vi.fn(),
      getPricingReport: vi.fn(),
      estimatePricingWhatIf: vi.fn(),
      runSimulation: vi.fn().mockResolvedValue(run),
      getDiscoveryTargets: vi.fn(),
      runDiscoveryPreview: vi.fn(),
      startAwsSso: vi.fn(),
      pollAwsSso: vi.fn(),
      listAwsSsoRoles: vi.fn(),
      assumeAwsSsoRole: vi.fn(),
      clearAwsSsoSession: vi.fn(),
      listMcpProposals: vi.fn(),
      previewMcpProposal: vi.fn(),
      decideMcpProposal: vi.fn()
    };
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_wp1"
        docRevision={4}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    fireEvent.click(screen.getByRole("button", { name: /Run Bounded Simulation/i }));
    expect(await screen.findByTestId("simulation-node-stats-table")).toBeTruthy();
    const tracesTbl = screen.getByTestId("simulation-traces-table");
    expect(within(tracesTbl).getByText("error")).toBeTruthy();
  });

  it("ArchitectureCanvas renders blank interactive canvas immediately when document is null and supports file drop", () => {
    const onDropFile = vi.fn();
    render(
      <ArchitectureCanvas
        api={{ searchCatalog: vi.fn(), getCatalogMetadata: vi.fn(), getCatalogAsset: vi.fn(), syncCatalog: vi.fn() } as never}
        document={null}
        layout={null}
        catalog={{ iconAssetBySlug: {} }}
        display={{ theme: "dark", resolvedTheme: "dark", fitSignal: 0 }}
        selection={{ selected: null, bottleneckNodeIds: new Set(), onSelect: vi.fn() }}
        mutations={{ onPinElements: vi.fn(), onDeleteElements: vi.fn(), onDropFile }}
      />
    );
    const canvas = screen.getByTestId("architecture-canvas");
    expect(canvas).toBeTruthy();
    expect(screen.queryByTestId("welcome-empty-state")).toBeNull();

    const file = new File(["schema_version: 1"], "arch.p2a.yaml", { type: "text/yaml" });
    fireEvent.drop(canvas, {
      dataTransfer: {
        types: ["Files"],
        getData: () => "",
        files: [file]
      }
    });
    expect(onDropFile).toHaveBeenCalledWith(file);
  });

  it("viewportInteraction helpers handle editable target guard, nudge delta, multi-reparent moves, and container label", () => {
    const input = document.createElement("input");
    const editableDiv = document.createElement("div");
    Object.defineProperty(editableDiv, "isContentEditable", { value: true });
    expect(isEditableKeyTarget(input)).toBe(true);
    expect(isEditableKeyTarget(editableDiv)).toBe(true);
    expect(isEditableKeyTarget(document.createElement("div"))).toBe(false);

    expect(computeNudgeDelta("ArrowRight", false)).toEqual({ dx: 2, dy: 0 });
    expect(computeNudgeDelta("ArrowUp", true)).toEqual({ dx: 0, dy: -20 });
    expect(computeNudgeDelta("KeyA", false)).toBeNull();

    const boxes = buildContainerBoxes([
      { id: "vpc_1", type: "awsContainer", position: { x: 0, y: 0 }, width: 400, height: 300, data: { label: "Prod VPC" } }
    ]);
    const moves = computeMultiReparentMoves(
      [
        { id: "n1", type: "awsService", position: { x: 50, y: 50 }, width: 64, height: 64, data: { parent: null } },
        { id: "n2", type: "awsService", position: { x: 600, y: 600 }, width: 64, height: 64, data: { parent: "vpc_1" } }
      ],
      boxes
    );
    expect(moves).toEqual([
      { id: "n1", parent: "vpc_1", position: { x: 50, y: 50 } },
      { id: "n2", parent: null, position: { x: 600, y: 600 } }
    ]);
    expect(resolveContainerDisplayName([{ id: "vpc_1", position: { x: 0, y: 0 }, data: { label: "Prod VPC" } }], "vpc_1")).toBe("Prod VPC");
  });
});
