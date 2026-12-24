import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Position, ReactFlowProvider } from "@xyflow/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { GovernanceApiPort, WorkbenchApiPort } from "../../api/client";
import { useTheme } from "../../hooks/useTheme";
import { CanvasInteractionContext, DEFAULT_CANVAS_INTERACTION } from "../canvas/canvasContext";
import { OrthogonalRustEdge } from "../canvas/nodes/OrthogonalRustEdge";
import { FindingsWorkbenchView } from "../governance/FindingsView";
import { TerraformWorkbenchView } from "../workbench/terraform/TerraformView";

let mockInternalNodes: Record<string, { dragging?: boolean; type?: string; width?: number; height?: number; internals?: { positionAbsolute: { x: number; y: number } } }> = {};

vi.mock("@xyflow/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@xyflow/react")>();
  return {
    ...actual,
    useInternalNode: (id: string) => mockInternalNodes[id],
    EdgeLabelRenderer: ({ children }: { children: React.ReactNode }) => (
      <div data-testid="edge-label-portal">{children}</div>
    )
  };
});

afterEach(() => {
  cleanup();
  mockInternalNodes = {};
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("Wave R15b Invariants: Rust Edge Geometry, Perf Fixes & Reactive System Theme", () => {
  it("OrthogonalRustEdge renders SVG <path> directly from Rust EdgeRoute.points & labelRect and falls back ONLY while dragging", () => {
    mockInternalNodes = {
      n1: { dragging: false, type: "awsService", width: 64, height: 64, internals: { positionAbsolute: { x: 100, y: 100 } } },
      n2: { dragging: false, type: "awsService", width: 64, height: 64, internals: { positionAbsolute: { x: 340, y: 220 } } }
    };

    const rustPoints = [
      { x: 164, y: 132 },
      { x: 252, y: 132 },
      { x: 252, y: 252 },
      { x: 340, y: 252 }
    ];
    const labelRect = { x: 220, y: 170, w: 64, h: 20 };

    const edgeProps = {
      id: "e_rust",
      source: "n1",
      target: "n2",
      sourceX: 164,
      sourceY: 132,
      targetX: 340,
      targetY: 252,
      sourcePosition: Position.Right,
      targetPosition: Position.Left,
      data: {
        points: rustPoints,
        labelRect,
        label: "HTTPS 443",
        direction: "bidirectional"
      }
    };

    const { container, rerender } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <svg>
            <OrthogonalRustEdge {...edgeProps} />
          </svg>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );

    const group = container.querySelector("[data-route-source]");
    expect(group?.getAttribute("data-route-source")).toBe("rust");

    const pathEl = container.querySelector("path.react-flow__edge-path");
    const dAttr = pathEl?.getAttribute("d") ?? "";
    expect(dAttr.startsWith("M 167 132")).toBe(true); // start pullback 3px for bidirectional arrow
    expect(dAttr).toContain("Q 252 132");
    expect(dAttr).toContain("Q 252 252");
    expect(dAttr.endsWith("L 337 252")).toBe(true); // end pullback 3px

    // Exact bidirectional arrowheads at Rust endpoints
    expect(container.querySelector("polygon[data-arrow='end']")?.getAttribute("transform")).toBe(
      "translate(340,252) rotate(0)"
    );
    expect(container.querySelector("polygon[data-arrow='start']")?.getAttribute("transform")).toBe(
      "translate(164,132) rotate(180)"
    );

    // Label positioned at exact Rust labelRect center (220 + 32 = 252, 170 + 10 = 180)
    const labelEl = screen.getByText("HTTPS 443");
    expect(labelEl.getAttribute("data-label-x")).toBe("252");
    expect(labelEl.getAttribute("data-label-y")).toBe("180");

    // While endpoint is dragging -> switches to live smooth-step fallback
    mockInternalNodes.n1 = { ...mockInternalNodes.n1, dragging: true };
    rerender(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <svg>
            <OrthogonalRustEdge {...edgeProps} />
          </svg>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );
    expect(container.querySelector("[data-route-source]")?.getAttribute("data-route-source")).toBe(
      "drag-fallback"
    );
  });

  it("OrthogonalRustEdge renders object EdgeSemanticStyle dashed/animated and direction='none' without arrowheads while staying on Rust points (WL-3)", () => {
    mockInternalNodes = {
      n1: { dragging: false, type: "awsService", width: 64, height: 64 },
      n2: { dragging: false, type: "awsService", width: 64, height: 64 }
    };
    const { container } = render(
      <ReactFlowProvider>
        <CanvasInteractionContext.Provider value={{ ...DEFAULT_CANVAS_INTERACTION, theme: "light", resolvedTheme: "light" }}>
          <svg>
            <OrthogonalRustEdge
              id="e_styled"
              source="n1"
              target="n2"
              sourceX={100}
              sourceY={100}
              targetX={300}
              targetY={100}
              sourcePosition={Position.Right}
              targetPosition={Position.Left}
              data={{
                points: [{ x: 100, y: 100 }, { x: 300, y: 100 }],
                direction: "none",
                style: { dashed: true, animated: true, emphasis: "primary" }
              }}
            />
          </svg>
        </CanvasInteractionContext.Provider>
      </ReactFlowProvider>
    );
    const group = container.querySelector("[data-route-source]");
    expect(group?.getAttribute("data-route-source")).toBe("rust");
    expect(group?.getAttribute("data-edge-direction")).toBe("none");
    expect(group?.getAttribute("data-edge-dashed")).toBe("true");
    expect(group?.getAttribute("data-edge-animated")).toBe("true");
    expect(container.querySelector("polygon[data-arrow='start']")).toBeNull();
    expect(container.querySelector("polygon[data-arrow='end']")).toBeNull();
    const pathEl = container.querySelector("path.react-flow__edge-path") as SVGPathElement | null;
    expect(pathEl?.style.strokeDasharray).toBe("6 4");
  });

  it("TerraformWorkbenchView fetches getTerraformBundle ONCE per docId even across file tab switches (P2-3)", async () => {
    const getTerraformBundle = vi.fn().mockResolvedValue({
      provenance: {
        generator_version: "p2a-iac/1",
        document_id: "doc_tf",
        document_revision: 3,
        page_id: "page_main",
        topology_fingerprint: "sha256:tf",
        catalog_content_hash: "sha256:cat"
      },
      files: {
        "main.tf": 'resource "aws_vpc" "main" {}\n',
        "providers.tf": 'provider "aws" { region = "us-east-1" }\n'
      },
      mapped_resources: ["aws_vpc.main"],
      unmapped_ids: [],
      warnings: [],
      requires_approval: true
    });
    const api: WorkbenchApiPort = {
      getTerraformBundle,
      getIacBundle: vi.fn(),
      downloadIacBundleZip: vi.fn(),
      getPricingReport: vi.fn(),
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
      decideMcpProposal: vi.fn()
    };

    const { container } = render(<TerraformWorkbenchView api={api} docId="doc_tf" />);
    await waitFor(() => expect(container.querySelector("pre")?.textContent).toContain('resource "aws_vpc" "main"'));
    expect(getTerraformBundle).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "providers.tf" }));
    await waitFor(() => expect(container.querySelector("pre")?.textContent).toContain('provider "aws"'));

    fireEvent.click(screen.getByRole("button", { name: "main.tf" }));
    await waitFor(() => expect(container.querySelector("pre")?.textContent).toContain('resource "aws_vpc" "main"'));
    expect(getTerraformBundle).toHaveBeenCalledTimes(1);
  });

  it("FindingsWorkbenchView debounces budget input by 300ms before triggering getReview + validateIac (P2-3)", async () => {
    vi.useFakeTimers();
    const getReview = vi.fn().mockResolvedValue({
      bundle: {
        review: {
          ruleset_version: "wa/1",
          ruleset_hash: "sha256:1234567890123456789012345",
          guardrail_passed: true,
          summary: { open_count: 0, unknown_count: 0, blocking_guardrails: 0 },
          findings: []
        },
        pricing: { total_monthly_usd_est: 42 },
        markdown_report: "# ok"
      }
    });
    const validateIac = vi.fn().mockResolvedValue({
      report: { valid: true, resource_addresses: ["aws_vpc.main"] }
    });
    const api: GovernanceApiPort = {
      getReview,
      previewFindingAutofix: vi.fn(),
      validateIac,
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
        docId="doc_find"
        onHighlightAffected={() => undefined}
        onJumpToCanvas={() => undefined}
      />
    );

    // Flush initial mount effect
    await act(async () => {
      await Promise.resolve();
    });
    expect(getReview).toHaveBeenCalledTimes(1);

    const budgetInput = screen.getByLabelText("Budget ($/mo)");
    fireEvent.change(budgetInput, { target: { value: "5" } });
    act(() => {
      vi.advanceTimersByTime(100);
    });
    fireEvent.change(budgetInput, { target: { value: "50" } });
    act(() => {
      vi.advanceTimersByTime(100);
    });
    fireEvent.change(budgetInput, { target: { value: "500" } });

    // Still not called during debounce window
    expect(getReview).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(310);
      await Promise.resolve();
    });

    expect(getReview).toHaveBeenCalledTimes(2);
    expect(getReview).toHaveBeenLastCalledWith("doc_find", { budget: 500, strict: false });
    expect(validateIac).toHaveBeenCalledTimes(2);
  });

  it("useTheme listens to matchMedia('(prefers-color-scheme: dark)') changes when mode is 'system'", async () => {
    let changeHandler: ((ev: MediaQueryListEvent) => void) | null = null;
    const mql = {
      matches: false,
      media: "(prefers-color-scheme: dark)",
      addEventListener: vi.fn((_ev: string, fn: (ev: MediaQueryListEvent) => void) => {
        changeHandler = fn;
      }),
      removeEventListener: vi.fn()
    };
    vi.stubGlobal("matchMedia", vi.fn(() => mql));

    const ThemeProbe: React.FC = () => {
      const { theme, resolvedTheme, setTheme } = useTheme("system");
      return (
        <div>
          <span data-testid="theme-state">{`${theme}:${resolvedTheme}`}</span>
          <button type="button" onClick={() => setTheme("light")}>
            ForceLight
          </button>
        </div>
      );
    };

    render(<ThemeProbe />);
    expect(screen.getByTestId("theme-state").textContent).toBe("system:light");
    expect(document.documentElement.dataset.theme).toBe("light");

    act(() => {
      changeHandler?.({ matches: true } as MediaQueryListEvent);
    });
    await waitFor(() => expect(screen.getByTestId("theme-state").textContent).toBe("system:dark"));
    expect(document.documentElement.dataset.theme).toBe("dark");

    // Explicit override ignores OS preference
    fireEvent.click(screen.getByRole("button", { name: "ForceLight" }));
    expect(screen.getByTestId("theme-state").textContent).toBe("light:light");
  });
});
