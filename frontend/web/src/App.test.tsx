import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { LocalCanvasApiClient } from "./api/client";
import type { ArchitectureDocument, LayoutResult, SseEnvelope } from "./api/types";
import { App } from "./App";

// Minimal ResizeObserver mock for @xyflow/react inside jsdom.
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

const MOCK_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "aws_sample", title: "AWS Sample Architecture" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "Main VPC" }],
        nodes: [
          {
            id: "alb",
            kind: "aws_service",
            label: "Application LB",
            parent: "vpc_1",
            catalog_ref: { slug: "elb_application_load_balancer" }
          }
        ],
        edges: []
      }
    }
  ]
};

const MOCK_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 600, h: 400 },
  topology_fingerprint: "sha256:topo-1",
  full_fingerprint: "sha256:full-1",
  containers: {
    vpc_1: {
      outer_rect: { x: 20, y: 20, w: 400, h: 240 },
      header_rect: { x: 20, y: 20, w: 400, h: 28 },
      content_rect: { x: 32, y: 56, w: 376, h: 192 }
    }
  },
  nodes: {
    alb: {
      body_rect: { x: 100, y: 90, w: 120, h: 76 },
      label_rect: { x: 100, y: 170, w: 120, h: 20 },
      label_lines: ["Application LB"]
    }
  },
  edges: {}
};

function createStubClient(hasInitialDoc = false): LocalCanvasApiClient {
  const client = new LocalCanvasApiClient("http://127.0.0.1:47831", "test-token");
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "getByokStatus").mockResolvedValue({
    openai: false,
    gemini: false,
    ollama: true,
    mock: true
  });
  vi.spyOn(client, "searchCatalog").mockResolvedValue({
    api_version: "1",
    asset_mode: "metadata-only",
    results: [
      {
        id: "aws:service:lambda",
        kind: "service",
        name: "AWS Lambda",
        slug: "lambda",
        asset: "icons/lambda.svg"
      }
    ]
  });
  vi.spyOn(client, "listDocuments").mockResolvedValue(
    hasInitialDoc
      ? [
          {
            id: "aws_sample",
            title: "AWS Sample Architecture",
            document_revision: 1,
            topology_fingerprint: "sha256:topo-1",
            full_fingerprint: "sha256:full-1"
          }
        ]
      : []
  );
  vi.spyOn(client, "getLayout").mockResolvedValue({
    api_version: "1",
    document_revision: 1,
    topology_fingerprint: "sha256:topo-1",
    full_fingerprint: "sha256:full-1",
    document: MOCK_DOC,
    validation: { issues: [] },
    layouts: [MOCK_LAYOUT]
  });
  vi.spyOn(client, "listVersions").mockResolvedValue([
    {
      version_id: "ver_1",
      document_revision: 1,
      actor: "web-user",
      summary: "Loaded AWS sample",
      created_at_epoch_secs: 1700000000
    }
  ]);
  return client;
}

describe("App Workbench UI (Sprint 1)", () => {
  it("renders Welcome Empty State with 3 primary action cards when workspace is empty", async () => {
    const client = createStubClient(false);
    render(<App client={client} />);

    expect(await screen.findByTestId("welcome-empty-state")).toBeTruthy();
    expect(screen.getByText("Load AWS Sample")).toBeTruthy();
    expect(screen.getByText("Import .p2a.yaml / .drawio")).toBeTruthy();
    expect(screen.getByText("Generate with AI")).toBeTruthy();
  });

  it("loads AWS sample from Welcome Empty State and renders interactive canvas", async () => {
    const client = createStubClient(false);
    const sampleSpy = vi.spyOn(client, "createFromSample").mockResolvedValue({
      document: MOCK_DOC,
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-1",
      summary: {
        id: "aws_sample",
        title: "AWS Sample Architecture",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1"
      },
      version: {
        version_id: "ver_1",
        document_revision: 1,
        actor: "web-user",
        summary: "Loaded AWS sample",
        created_at_epoch_secs: 1700000000
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });

    render(<App client={client} />);
    const btn = await screen.findByText("Load AWS Sample");
    fireEvent.click(btn);

    await waitFor(() => expect(sampleSpy).toHaveBeenCalledWith("aws_workload_discovery"));
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
  });

  it("enforces AI Preview -> Approve & Commit workflow (never auto-commits)", async () => {
    const client = createStubClient(true);
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_abc",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      diff: {
        patch_summary: "Add CloudFront CDN",
        bullet_lines: ["+ add_node cloudfront (CloudFront)"],
        has_destructive_deletes: false
      }
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal").mockResolvedValue({
      document: { ...MOCK_DOC, document_revision: 2 },
      version: {
        version_id: "ver_2",
        document_revision: 2,
        actor: "web-user",
        summary: "Add CloudFront CDN",
        created_at_epoch_secs: 1700000100
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalled());
    expect(commitSpy).not.toHaveBeenCalled();

    expect(await screen.findByTestId("ai-proposal-card")).toBeTruthy();
    expect(screen.getByText("Add CloudFront CDN")).toBeTruthy();

    fireEvent.click(screen.getByText("Approve & Commit"));
    await waitFor(() => expect(commitSpy).toHaveBeenCalledTimes(1));
  });

  it("switches to Terraform and Pricing workbench tabs and displays offline reports", async () => {
    const client = createStubClient(true);
    vi.spyOn(client, "getTerraformBundle").mockResolvedValue({
      provenance: {
        generator_version: "p2a-iac/1",
        document_id: "aws_sample",
        document_revision: 1,
        page_id: "page_main",
        topology_fingerprint: "sha256:topo-1",
        catalog_content_hash: "sha256:cat"
      },
      files: {
        "main.tf": 'resource "aws_vpc" "vpc_1" {}\n',
        "providers.tf": 'provider "aws" {}\n'
      },
      mapped_resources: ["aws_vpc.vpc_1"],
      unmapped_ids: [],
      warnings: [],
      requires_approval: true
    });
    vi.spyOn(client, "getPricingReport").mockResolvedValue({
      engine_version: "p2a-pricing/1",
      price_source: "offline-snapshot",
      effective_date: "2026-12-01",
      ttl_days: 30,
      confidence: "estimate",
      currency: "USD",
      region: "us-east-1",
      document_id: "aws_sample",
      document_revision: 1,
      topology_fingerprint: "sha256:topo-1",
      line_items: [
        {
          node_id: "alb",
          label: "Application LB",
          service_key: "elb_application_load_balancer",
          monthly_usd_min: 18,
          monthly_usd_est: 24,
          monthly_usd_max: 35,
          assumption: "1 ALB + 1 LCU"
        }
      ],
      totals_by_container: { vpc_1: 24 },
      total_monthly_usd_min: 18,
      total_monthly_usd_est: 24,
      total_monthly_usd_max: 35,
      unpriced_node_ids: []
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Terraform/i }));
    expect(await screen.findByText(/requires_approval: true/)).toBeTruthy();
    expect(screen.getByText(/resource "aws_vpc" "vpc_1"/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Pricing/i }));
    expect(await screen.findByText("Offline Monthly AWS Cost Estimate")).toBeTruthy();
    expect(screen.getAllByText("$24.00").length).toBeGreaterThanOrEqual(1);
  });

  it("updates RAM-only BYOK key via POST /api/v1/session/byok", async () => {
    const client = createStubClient(true);
    const byokSpy = vi.spyOn(client, "setByokKey").mockResolvedValue({
      openai: true,
      gemini: false,
      ollama: true,
      mock: true
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByText("BYOK"));
    const input = await screen.findByPlaceholderText("Paste API key (RAM only)");
    fireEvent.change(input, { target: { value: "sk-test-ram-key" } });
    fireEvent.click(screen.getByText("Set RAM Key"));

    await waitFor(() => expect(byokSpy).toHaveBeenCalledWith("openai", "sk-test-ram-key"));
  });

  it("auto-resets built-in AWS examples on initial mount/reload and shows Save Copy button", async () => {
    const exampleDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      meta: {
        id: "sample_ha_three_tier",
        title: "High-Availability 3-Tier Web App",
        tags: ["p2a-example", "sample:ha_three_tier"]
      }
    };
    const client = createStubClient(false);
    vi.spyOn(client, "listDocuments").mockResolvedValue([
      {
        id: "sample_ha_three_tier",
        title: "High-Availability 3-Tier Web App",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1"
      }
    ]);
    vi.spyOn(client, "getLayout").mockResolvedValue({
      api_version: "1",
      document_revision: 1,
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-1",
      document: exampleDoc,
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });
    const resetSpy = vi.spyOn(client, "resetSample").mockResolvedValue({
      document: { ...exampleDoc, document_revision: 2 },
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-1",
      summary: {
        id: "sample_ha_three_tier",
        title: "High-Availability 3-Tier Web App",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1"
      },
      version: {
        version_id: "ver_reset",
        document_revision: 2,
        actor: "web-user",
        summary: "Auto-reset AWS example",
        created_at_epoch_secs: 1700000200
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT],
      reset: true
    });

    window.history.replaceState(null, "", "/#doc=sample_ha_three_tier");
    render(<App client={client} />);
    await waitFor(() => expect(resetSpy).toHaveBeenCalledWith("sample_ha_three_tier"));
    expect(await screen.findByText(/Reset AWS example/i)).toBeTruthy();
    expect(await screen.findByRole("button", { name: /Save Copy/i })).toBeTruthy();
  });

  it("creates a new named personal canvas directly from the My Canvases dropdown", async () => {
    const client = createStubClient(true);
    const sampleSpy = vi.spyOn(client, "createFromSample").mockResolvedValue({
      document: {
        ...MOCK_DOC,
        meta: { id: "my_aws_architecture_2", title: "Payment Platform" }
      },
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: {
        id: "my_aws_architecture_2",
        title: "Payment Platform",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-2",
        full_fingerprint: "sha256:full-2"
      },
      version: {
        version_id: "ver_new",
        document_revision: 1,
        actor: "web-user",
        summary: "Created new blank AWS project",
        created_at_epoch_secs: 1700000300
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });

    render(<App client={client} />);
    const switcher = await screen.findByRole("button", { name: /Active architecture document/i });
    fireEvent.click(switcher);

    const nameInput = await screen.findByLabelText(/New canvas name/i);
    fireEvent.change(nameInput, { target: { value: "Payment Platform" } });
    fireEvent.click(screen.getByRole("button", { name: /^New$/i }));

    await waitFor(() =>
      expect(sampleSpy).toHaveBeenCalledWith("blank", { title: "Payment Platform" })
    );
  });

  it("renames a personal canvas inline from the My Canvases dropdown with CAS revision", async () => {
    const client = createStubClient(true);
    const saveSpy = vi.spyOn(client, "saveDocument").mockResolvedValue({
      document: {
        id: "aws_sample",
        title: "Core VPC Platform",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-2"
      },
      version: {
        version_id: "ver_rename",
        document_revision: 2,
        actor: "web-user",
        summary: 'Renamed canvas to "Core VPC Platform"',
        created_at_epoch_secs: 1700000400
      }
    });

    render(<App client={client} />);
    const switcher = await screen.findByRole("button", { name: /Active architecture document/i });
    fireEvent.click(switcher);

    fireEvent.click(await screen.findByRole("button", { name: /Rename AWS Sample Architecture/i }));
    const renameInput = await screen.findByLabelText(/^Rename canvas$/i);
    fireEvent.change(renameInput, { target: { value: "Core VPC Platform" } });
    fireEvent.click(screen.getByRole("button", { name: /Save canvas name/i }));

    await waitFor(() =>
      expect(saveSpy).toHaveBeenCalledWith(
        expect.objectContaining({
          document_revision: 2,
          meta: expect.objectContaining({ id: "aws_sample", title: "Core VPC Platform" })
        }),
        1,
        'Renamed canvas to "Core VPC Platform"'
      )
    );
    expect(await screen.findByText(/Core VPC Platform \(r2\)/i)).toBeTruthy();
  });

  it("renders visual diff preview overlay on canvas before commit and snaps back on toggle/Discard", async () => {
    const client = createStubClient(true);
    const previewDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      pages: [
        {
          ...MOCK_DOC.pages[0],
          topology: {
            ...MOCK_DOC.pages[0].topology,
            nodes: [
              ...MOCK_DOC.pages[0].topology.nodes,
              {
                id: "cloudfront",
                kind: "aws_service",
                label: "Amazon CloudFront",
                catalog_ref: { slug: "amazon-cloudfront" }
              }
            ],
            edges: [{ id: "e_cf_alb", from: "cloudfront", to: "alb", label: "HTTPS" }]
          }
        }
      ]
    };
    const previewLayout: LayoutResult = {
      ...MOCK_LAYOUT,
      nodes: {
        ...MOCK_LAYOUT.nodes,
        cloudfront: {
          body_rect: { x: 20, y: 10, w: 96, h: 64 },
          label_rect: { x: 20, y: 78, w: 96, h: 20 },
          label_lines: ["Amazon CloudFront"]
        }
      },
      edges: {
        e_cf_alb: {
          points: [
            { x: 116, y: 42 },
            { x: 100, y: 90 }
          ]
        }
      }
    };

    vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_visual",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      proposed_document: previewDoc,
      preview_layout: previewLayout,
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      diff: {
        patch_summary: "Add CloudFront CDN",
        bullet_lines: ["+ node 'cloudfront' (Amazon CloudFront)"],
        added_nodes: ["cloudfront"],
        added_edges: ["e_cf_alb"],
        has_destructive_deletes: false
      }
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByText("Propose Semantic Patch"));

    const previewBanner = await screen.findByTestId("canvas-preview-banner");
    expect(previewBanner.textContent).toContain("AI Preview Mode — Not committed yet");
    expect(commitSpy).not.toHaveBeenCalled();

    // Toggle visual preview OFF -> banner disappears, canvas reverts to committed doc.
    fireEvent.click(await screen.findByTestId("toggle-visual-preview"));
    await waitFor(() => expect(screen.queryByTestId("canvas-preview-banner")).toBeNull());

    // Toggle back ON -> banner reappears, then Discard clears proposal and overlay.
    fireEvent.click(screen.getByTestId("toggle-visual-preview"));
    const restoredBanner = await screen.findByTestId("canvas-preview-banner");
    fireEvent.click(within(restoredBanner).getByRole("button", { name: /^Discard$/i }));

    await waitFor(() => expect(screen.queryByTestId("canvas-preview-banner")).toBeNull());
    expect(screen.queryByTestId("ai-proposal-card")).toBeNull();
    expect(commitSpy).not.toHaveBeenCalled();
  });

  it("supports OpenAI-compatible BYOK base URL and Test Key connectivity check", async () => {
    const client = createStubClient(true);
    const setByokSpy = vi.spyOn(client, "setByokKey").mockResolvedValue({
      openai: false,
      gemini: false,
      bedrock: false,
      openai_compatible: true,
      openai_compatible_base_url: "https://openrouter.ai/api/v1/chat/completions",
      ollama: true,
      mock: true
    });
    const testByokSpy = vi.spyOn(client, "testByokProvider").mockResolvedValue({
      api_version: "1",
      provider: "openai_compatible",
      ok: true,
      status: "connected",
      message: "Endpoint reachable",
      latency_ms: 42
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByText("BYOK"));
    fireEvent.change(await screen.findByLabelText("BYOK Provider"), {
      target: { value: "openai_compatible" }
    });
    fireEvent.click(await screen.findByRole("button", { name: /^OpenRouter$/i }));
    fireEvent.change(screen.getByPlaceholderText("Paste API key (RAM only)"), {
      target: { value: "sk-or-test-key" }
    });
    fireEvent.click(screen.getByText("Set RAM Key"));

    await waitFor(() =>
      expect(setByokSpy).toHaveBeenCalledWith(
        "openai_compatible",
        "sk-or-test-key",
        "https://openrouter.ai/api/v1/chat/completions"
      )
    );

    fireEvent.click(screen.getByRole("button", { name: /Test Key/i }));
    await waitFor(() =>
      expect(testByokSpy).toHaveBeenCalledWith("openai_compatible", undefined)
    );
    const resultEl = await screen.findByTestId("byok-test-result");
    expect(resultEl.textContent).toContain("connected");
    expect(resultEl.textContent).toContain("42ms");
  });

  it("forwards active canvas selection to proposeAiEdit and renders live SSE ai_progress events", async () => {
    const client = createStubClient(true);
    let sseListener: ((env: SseEnvelope) => void) | null = null;
    vi.spyOn(client, "subscribeEvents").mockImplementation((cb) => {
      sseListener = cb;
      return () => {
        sseListener = null;
      };
    });

    let resolveProposal: ((v: Awaited<ReturnType<LocalCanvasApiClient["proposeAiEdit"]>>) => void) | null =
      null;
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveProposal = resolve;
        })
    );

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Select node "alb" via Outline sidebar so selection state is active in App.tsx.
    fireEvent.click(screen.getByTestId("dock-outline"));
    fireEvent.click(await screen.findByRole("button", { name: /Application LB/i }));

    fireEvent.click(screen.getByTestId("dock-ai"));
    const selPill = await screen.findByTestId("ai-selection-pill");
    expect(selPill.textContent).toContain("Targeting: node alb");

    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));

    const [, , , , callOpts] = proposeSpy.mock.calls[0];
    expect(callOpts?.selection).toEqual({ selected_nodes: ["alb"] });
    expect(callOpts?.requestId).toBeTruthy();

    // Emit matching live SSE ai_progress event while proposal is in-flight.
    act(() => {
      sseListener?.({
        schema_version: 1,
        event: "ai_progress",
        data: {
          request_id: callOpts?.requestId,
          provider: "mock",
          stage: "self_healing",
          round: 2,
          max_rounds: 3,
          message: "Self-healing AWS scope round 2/3"
        }
      });
    });

    const feed = await screen.findByTestId("ai-progress-feed");
    expect(feed.textContent).toContain("Self-healing AWS scope round 2/3");

    act(() => {
      resolveProposal?.({
        proposal_id: "prop_sel",
        document_id: "aws_sample",
        status: "ready_for_approval",
        rounds_used: 2,
        requires_approval: true,
        committed: false,
        provenance: {
          document_id: "aws_sample",
          base_document_revision: 1,
          base_topology_fingerprint: "sha256:topo-1",
          provider_id: "mock",
          model_id: "mock-v1"
        },
        diff: { patch_summary: "Updated ALB", bullet_lines: [], has_destructive_deletes: false }
      });
    });
    expect(await screen.findByTestId("ai-proposal-card")).toBeTruthy();
  });

  it("attaches diagram image in Vision flow and forwards base64 payload to generateAiArchitecture", async () => {
    const client = createStubClient(true);
    const generateSpy = vi.spyOn(client, "generateAiArchitecture").mockResolvedValue({
      proposal_id: "prop_vision",
      document_id: "vision_arch",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "vision_arch",
        base_document_revision: 0,
        base_topology_fingerprint: "sha256:empty",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      diff: {
        patch_summary: "Reconstructed diagram from image",
        bullet_lines: ["+ node 'vision_cloudfront'"],
        added_nodes: ["vision_cloudfront"],
        has_destructive_deletes: false
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByRole("button", { name: /^Generate New$/i }));

    const fileInput = await screen.findByTestId("ai-image-input");
    const pngBytes = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
    const file = new File([pngBytes], "aws-board.png", { type: "image/png" });
    fireEvent.change(fileInput, { target: { files: [file] } });

    expect(await screen.findByText("aws-board.png")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: /Generate Preview/i }));

    await waitFor(() => expect(generateSpy).toHaveBeenCalledTimes(1));
    const [, opts] = generateSpy.mock.calls[0];
    expect(opts?.requestId).toBeTruthy();
    expect(opts?.image).toEqual({
      mime_type: "image/png",
      base64_data: expect.any(String)
    });
    expect(opts?.image?.base64_data.length).toBeGreaterThan(0);
  });
});
