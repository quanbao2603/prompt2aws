import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { WorkbenchApiPort } from "../../../api/client";
import type { ArchitectureDocument, SimulationRun } from "../../../api/types";
import { SimulationWorkbenchView } from "./SimulationView";

afterEach(() => {
  cleanup();
});

function makeDoc(): ArchitectureDocument {
  return {
    schema_version: 1,
    document_revision: 1,
    meta: { id: "doc_sim", title: "Sim Doc", default_region: "us-east-1" },
    pages: [
      {
        id: "page_main",
        name: "Main",
        direction: "LR",
        profiles: ["aws"],
        topology: {
          containers: [],
          nodes: [
            { id: "orchestrator_lambda", kind: "service", label: "Orchestrator Lambda", metadata: {} },
            { id: "bedrock", kind: "service", label: "Amazon Bedrock", metadata: {} }
          ],
          edges: [],
          annotations: []
        },
        layout_overrides: {}
      }
    ]
  };
}

function makeRun(): SimulationRun {
  return {
    run_id: "sim_test_1",
    document_id: "doc_sim",
    document_revision: 1,
    mode: "pure",
    status: "succeeded",
    started_at: "deterministic-sim",
    metrics: {
      initial_requests: 250,
      routing_mode: "fan_out",
      events_processed: 1200,
      completed_requests: 950,
      unique_requests_completed: 240,
      branch_completions: 950,
      fan_out_factor: 3.82,
      errors: 50,
      throttles: 50,
      queue_drops: 0,
      cache_hits: 2,
      control_edges_skipped: 1,
      effective_rps: 500,
      cycle_drops: 0,
      p50_latency_ms: 120,
      p95_latency_ms: 650,
      p99_latency_ms: 700,
      bottleneck_node_ids: ["orchestrator_lambda"],
      node_stats: [
        {
          node_id: "orchestrator_lambda",
          visits: 250,
          errors: 50,
          throttles: 50,
          queue_drops: 0,
          cache_hits: 0,
          max_queue_depth: 4,
          avg_queue_wait_ms: 35,
          p50_latency_ms: 320,
          p95_latency_ms: 650,
          bottleneck_score: 120,
          is_bottleneck: true,
          bottleneck_reason: "50 throttles · 50 errors · high p95 650.0 ms"
        },
        {
          node_id: "bedrock",
          visits: 250,
          errors: 0,
          throttles: 0,
          queue_drops: 0,
          cache_hits: 2,
          max_queue_depth: 0,
          avg_queue_wait_ms: 0,
          p50_latency_ms: 2.4,
          p95_latency_ms: 580,
          bottleneck_score: 87,
          is_bottleneck: false,
          bottleneck_reason: null
        }
      ],
      resolved_node_profiles: {
        orchestrator_lambda: { latency_ms: 12, concurrency_limit: 10 },
        bedrock: { latency_ms: 2.4 }
      }
    },
    traces: [
      { request_id: 0, node_id: "bedrock", hop: 0, outcome: "ok", latency_ms: 2.4 },
      { request_id: 1, node_id: "orchestrator_lambda", hop: 1, outcome: "throttled", latency_ms: 580 }
    ],
    errors: []
  };
}

function makeApi(run: SimulationRun): WorkbenchApiPort {
  return {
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
  } as unknown as WorkbenchApiPort;
}

describe("SimulationWorkbenchView v2 upgrades", () => {
  it("forwards RPS, burst, control-flow flag, routing mode, and bottleneck reason with human labels", async () => {
    const run = makeRun();
    const api = makeApi(run);
    const onHighlight = vi.fn();
    const onJump = vi.fn();
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        activePageId="page_main"
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={onHighlight}
        onJumpToCanvas={onJump}
      />
    );

    fireEvent.click(screen.getByTestId("sim-preset-1000"));
    fireEvent.change(screen.getByTestId("sim-input-rps"), { target: { value: "500" } });
    fireEvent.change(screen.getByTestId("sim-input-burst"), { target: { value: "2" } });
    fireEvent.click(screen.getByTestId("sim-include-control-flow"));
    fireEvent.click(screen.getByTestId("sim-routing-single_path"));
    fireEvent.click(screen.getByRole("button", { name: /Run Bounded Simulation/i }));

    await waitFor(() => {
      expect(api.runSimulation).toHaveBeenCalledWith("doc_sim", {
        page_id: "page_main",
        seed: 42,
        initial_requests: 1000,
        max_events: 50000,
        target_rps: 500,
        burst_multiplier: 2,
        include_control_flow: true,
        routing_mode: "single_path"
      });
    });

    expect(screen.getAllByText("Orchestrator Lambda").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByTestId("sim-kpi-completion").textContent).toContain("250 initial");
    expect(screen.getByTestId("sim-kpi-completion").textContent).toContain("3.82× fan-out");
    expect(screen.getByTestId("sim-kpi-completion").textContent).toContain("Unique requests completed: 240 / 250");

    fireEvent.click(screen.getByTestId("sim-bottleneck-chip-orchestrator_lambda"));
    expect(onHighlight).toHaveBeenCalledWith(["orchestrator_lambda"]);
    expect(onJump).toHaveBeenCalled();
  });

  it("What-If panel injects fault override and forwards node_overrides on re-run", async () => {
    const run = makeRun();
    const api = makeApi(run);
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("simulation-whatif-toggle"));
    expect(screen.getByTestId("simulation-whatif-panel")).toBeTruthy();
    fireEvent.change(screen.getByTestId("sim-whatif-node-select"), {
      target: { value: "bedrock" }
    });
    fireEvent.click(screen.getByTestId("sim-preset-fault20"));
    fireEvent.click(screen.getByTestId("sim-whatif-apply-btn"));

    await waitFor(() => {
      expect(api.runSimulation).toHaveBeenCalledWith(
        "doc_sim",
        expect.objectContaining({
          node_overrides: {
            bedrock: { failure_rate_pct: 20 }
          }
        })
      );
    });
  });

  it("filters traces treating throttled as error and sorts node stats", async () => {
    const run = makeRun();
    const api = makeApi(run);
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    fireEvent.click(screen.getByRole("button", { name: /Run Bounded Simulation/i }));
    const tracesTbl = await screen.findByTestId("simulation-traces-table");
    expect(within(tracesTbl).getByText("ok")).toBeTruthy();
    expect(within(tracesTbl).getByText("throttled")).toBeTruthy();

    fireEvent.click(screen.getByTestId("sim-trace-filter-errors"));
    const errTraces = screen.getByTestId("simulation-traces-table");
    expect(within(errTraces).getByText("throttled")).toBeTruthy();
    expect(within(errTraces).queryByText("ok")).toBeNull();

    fireEvent.change(screen.getByTestId("sim-node-sort"), { target: { value: "p95" } });
    const nodeTbl = screen.getByTestId("simulation-node-stats-table");
    const firstRow = within(nodeTbl).getAllByRole("row")[1];
    expect(firstRow.textContent).toContain("Orchestrator Lambda");
  });

  it("keeps manual What-If node selection after Tune and re-focuses on repeated Tune click", async () => {
    const run = makeRun();
    const api = makeApi(run);
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        activePageId="page_main"
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    fireEvent.click(screen.getByRole("button", { name: /Run Bounded Simulation/i }));
    await screen.findByTestId("simulation-node-stats-table");

    fireEvent.click(screen.getByTestId("sim-tune-node-orchestrator_lambda"));
    const select = screen.getByTestId("sim-whatif-node-select") as HTMLSelectElement;
    expect(select.value).toBe("orchestrator_lambda");

    fireEvent.change(select, { target: { value: "bedrock" } });
    expect(select.value).toBe("bedrock");

    fireEvent.click(screen.getByTestId("sim-tune-node-orchestrator_lambda"));
    expect((screen.getByTestId("sim-whatif-node-select") as HTMLSelectElement).value).toBe(
      "orchestrator_lambda"
    );
  });

  it("clears stale run results on project or page switch and restores from matching cache", async () => {
    const run = makeRun();
    const api = makeApi(run);
    const twoPageDoc: ArchitectureDocument = {
      ...makeDoc(),
      pages: [
        ...makeDoc().pages,
        {
          id: "page_secondary",
          name: "Secondary",
          direction: "LR",
          profiles: ["aws"],
          topology: {
            containers: [],
            nodes: [{ id: "s3", kind: "storage", label: "Assets Bucket", metadata: {} }],
            edges: [],
            annotations: []
          },
          layout_overrides: {}
        }
      ]
    };
    const cachedRun = { key: "doc_sim:1:page_main", run };
    const { rerender } = render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={twoPageDoc}
        activePageId="page_main"
        cachedRun={cachedRun}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    expect(screen.getByTestId("simulation-node-stats-table")).toBeTruthy();

    // Switch project: stale cachedRun from doc_sim must not bleed into doc_other.
    rerender(
      <SimulationWorkbenchView
        api={api}
        docId="doc_other"
        docRevision={1}
        document={twoPageDoc}
        activePageId="page_main"
        cachedRun={cachedRun}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    expect(screen.queryByTestId("simulation-node-stats-table")).toBeNull();
    expect(screen.getByText(/Quick Start: Measure Latency/i)).toBeTruthy();

    // Returning to original project restores matching cachedRun.
    rerender(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={twoPageDoc}
        activePageId="page_main"
        cachedRun={cachedRun}
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    expect(screen.getByTestId("simulation-node-stats-table")).toBeTruthy();
  });

  it("forwards cold_start_enabled override and cleans empty override entry on auto", async () => {
    const run = makeRun();
    const api = makeApi(run);
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        activePageId="page_main"
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    fireEvent.click(screen.getByTestId("simulation-whatif-toggle"));
    const coldSelect = screen.getByTestId("sim-whatif-cold-start") as HTMLSelectElement;
    expect(coldSelect.value).toBe("auto");

    fireEvent.change(coldSelect, { target: { value: "off" } });
    expect(coldSelect.value).toBe("off");
    fireEvent.click(screen.getByTestId("sim-whatif-apply-btn"));
    await waitFor(() => {
      expect(api.runSimulation).toHaveBeenCalledWith(
        "doc_sim",
        expect.objectContaining({
          node_overrides: {
            orchestrator_lambda: { cold_start_enabled: false }
          }
        })
      );
    });

    fireEvent.change(screen.getByTestId("sim-whatif-cold-start"), { target: { value: "auto" } });
    expect(screen.queryByTestId("sim-whatif-clear-all")).toBeNull();
  });

  it("blocks non-numeric characters, sanitizes pasted values, clamps max, and restores required fallback", async () => {
    const run = makeRun();
    const api = makeApi(run);
    render(
      <SimulationWorkbenchView
        api={api}
        docId="doc_sim"
        docRevision={1}
        document={makeDoc()}
        activePageId="page_main"
        highlightedBottlenecks={new Set()}
        onHighlightBottlenecks={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );
    fireEvent.click(screen.getByTestId("simulation-whatif-toggle"));

    const concurrency = screen.getByTestId("sim-whatif-concurrency") as HTMLInputElement;
    for (const badKey of ["-", "+", "e", "E", ".", "a"]) {
      const ev = new KeyboardEvent("keydown", { key: badKey, bubbles: true, cancelable: true });
      concurrency.dispatchEvent(ev);
      expect(ev.defaultPrevented).toBe(true);
    }
    const digitEv = new KeyboardEvent("keydown", { key: "4", bubbles: true, cancelable: true });
    concurrency.dispatchEvent(digitEv);
    expect(digitEv.defaultPrevented).toBe(false);

    const rps = screen.getByTestId("sim-whatif-rps") as HTMLInputElement;
    fireEvent.change(rps, { target: { value: "--abc++" } });
    expect(rps.value).toBe("");
    const rpsNegEv = new KeyboardEvent("keydown", { key: "-", bubbles: true, cancelable: true });
    rps.dispatchEvent(rpsNegEv);
    expect(rpsNegEv.defaultPrevented).toBe(true);

    const latency = screen.getByTestId("sim-whatif-latency") as HTMLInputElement;
    fireEvent.change(latency, { target: { value: "12.3.4abc" } });
    expect(latency.value).toBe("12.34");
    fireEvent.change(latency, { target: { value: "0." } });
    expect(latency.value).toBe("0.");
    fireEvent.change(latency, { target: { value: "0.5" } });
    expect(latency.value).toBe("0.5");

    const failure = screen.getByTestId("sim-whatif-failure") as HTMLInputElement;
    fireEvent.change(failure, { target: { value: "250" } });
    expect(failure.value).toBe("100");

    fireEvent.click(screen.getByTestId("sim-whatif-apply-btn"));
    await waitFor(() => {
      expect(api.runSimulation).toHaveBeenCalledWith(
        "doc_sim",
        expect.objectContaining({
          node_overrides: {
            orchestrator_lambda: { latency_ms: 0.5, failure_rate_pct: 100 }
          }
        })
      );
    });

    const reqInput = screen.getByTestId("sim-input-requests") as HTMLInputElement;
    fireEvent.change(reqInput, { target: { value: "" } });
    expect(reqInput.value).toBe("");
    fireEvent.blur(reqInput);
    expect(reqInput.value).toBe("100");
  });
});
