import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiClientError, LocalCanvasApiClient } from "./api/client";
import type {
  ArchitectureDocument,
  LayoutResult,
  McpProposalSummaryDto,
  SseEnvelope,
  TerraformBundle
} from "./api/types";
import { App } from "./App";
import { CatalogSidebar } from "./components/CatalogSidebar";
import { FindingsWorkbenchView } from "./components/governance/FindingsView";
import { PropertiesPanel } from "./components/PropertiesPanel";
import { DiscoveryWorkbenchView } from "./components/workbench/DiscoveryView";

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
  const client = new LocalCanvasApiClient({
    json: {
      requestJson: vi.fn().mockRejectedValue(new Error("Unexpected unmocked requestJson in App.test.tsx"))
    },
    binary: {
      requestArrayBuffer: vi.fn().mockRejectedValue(new Error("Unexpected unmocked requestArrayBuffer in App.test.tsx"))
    },
    events: {
      subscribeEvents: vi.fn(() => () => undefined)
    },
    icons: {
      fetchIconDataUrl: vi.fn().mockResolvedValue(null)
    }
  });
  vi.spyOn(client, "subscribeEvents").mockReturnValue(() => undefined);
  vi.spyOn(client, "getHealth").mockResolvedValue({
    api_version: "1",
    status: "ok",
    network_state: "local-only",
    catalog_asset_mode: "metadata-only"
  });
  vi.spyOn(client, "listSessionModels").mockResolvedValue([]);
  vi.spyOn(client, "listChatMessages").mockResolvedValue([]);
  vi.spyOn(client, "clearChatMessages").mockResolvedValue({
    document_id: "aws_sample",
    cleared: 0
  });
  vi.spyOn(client, "getCatalogMetadata").mockResolvedValue({
    api_version: "1",
    container_allowed_parents: { aws_cloud: [], vpc: ["aws_cloud", "region"] },
    services: [
      {
        entry_id: "aws:service:lambda",
        slug: "lambda",
        name: "AWS Lambda",
        scope: "Regional",
        short_label: "Lambda",
        description: "Serverless compute for event-driven functions.",
        semantic_tags: ["compute"]
      }
    ],
    quick_connect_slugs: ["lambda"],
    builtin_containers: [
      {
        id: "group:aws-cloud-logo",
        kind: "aws_cloud",
        name: "AWS Cloud",
        slug: "aws-cloud-logo",
        asset: "icons/groups/aws-cloud-logo_dark.svg",
        asset_dark: "icons/groups/aws-cloud-logo.svg"
      }
    ]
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
  vi.spyOn(client, "listMcpProposals").mockResolvedValue({
    api_version: "1",
    schema_version: 1,
    proposals: []
  });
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
    const btn = await screen.findByTestId("welcome-load-sample-btn");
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
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Add edge CDN" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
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
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Terraform/i }));
    expect(await screen.findByText(/requires_approval: true/)).toBeTruthy();
    expect(screen.getByText(/resource "aws_vpc" "vpc_1"/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Pricing/i }));
    expect(await screen.findByText("Offline Monthly AWS Cost Estimate")).toBeTruthy();
    expect(screen.getAllByText("$24.00").length).toBeGreaterThanOrEqual(1);
  });

  it("integrates AI Models inside the left AI Architect drawer (no standalone dock-models), adds an Anthropic Compatible model, tests it, and returns via Back to select it", async () => {
    const client = createStubClient(true);
    const savedProfile = {
      id: "model_ant_1",
      provider_preset: "Anthropic Compatible",
      protocol: "anthropic_compatible" as const,
      model_id: "claude-3-7-sonnet-20250219",
      base_url: "https://api.anthropic.com/v1/messages",
      has_api_key: true
    };
    const testSpy = vi.spyOn(client, "testSessionModel").mockResolvedValue({
      api_version: "1",
      provider: "anthropic_compatible",
      ok: true,
      status: "connected",
      message: "Anthropic endpoint reachable",
      latency_ms: 58
    });
    const saveSpy = vi.spyOn(client, "saveSessionModel").mockResolvedValue({
      model: savedProfile,
      models: [savedProfile]
    });
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_ant",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "anthropic_compatible",
        model_id: "claude-3-7-sonnet-20250219"
      },
      diff: {
        patch_summary: "Added WAF via Anthropic Compatible",
        bullet_lines: ["+ add_node waf"],
        has_destructive_deletes: false
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Standalone dock-models button must NOT exist on the tool dock.
    expect(screen.queryByTestId("dock-models")).toBeNull();

    // Open left AI Architect drawer and switch into the integrated AI Models view.
    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));
    const modelsSidebar = await within(aiDrawer).findByTestId("ai-models-sidebar");

    const providerSelect = within(modelsSidebar).getByLabelText("Provider") as HTMLSelectElement;
    expect(within(providerSelect).getByRole("option", { name: "OpenAI Compatible" })).toBeTruthy();
    expect(
      within(providerSelect).getByRole("option", { name: "Anthropic Compatible" })
    ).toBeTruthy();

    fireEvent.change(providerSelect, { target: { value: "Anthropic Compatible" } });
    const apiKeyInput = within(modelsSidebar).getByLabelText("API Key") as HTMLInputElement;
    fireEvent.change(apiKeyInput, { target: { value: "sk-ant-ram-secret" } });

    // Test connection before saving.
    fireEvent.click(within(modelsSidebar).getByTestId("model-form-test"));
    await waitFor(() =>
      expect(testSpy).toHaveBeenCalledWith({
        protocol: "anthropic_compatible",
        model_id: "claude-3-7-sonnet-20250219",
        api_key: "sk-ant-ram-secret",
        base_url: "https://api.anthropic.com/v1/messages"
      })
    );
    const testResult = await within(modelsSidebar).findByTestId("model-form-test-result");
    expect(testResult.textContent).toContain("connected");
    expect(testResult.textContent).toContain("58ms");

    // Save model into server RAM -> API key input clears and model becomes active.
    fireEvent.click(within(modelsSidebar).getByTestId("model-form-submit"));
    await waitFor(() =>
      expect(saveSpy).toHaveBeenCalledWith({
        provider_preset: "Anthropic Compatible",
        protocol: "anthropic_compatible",
        model_id: "claude-3-7-sonnet-20250219",
        api_key: "sk-ant-ram-secret",
        base_url: "https://api.anthropic.com/v1/messages"
      })
    );
    expect(apiKeyInput.value).toBe("");
    expect(await within(modelsSidebar).findByTestId("session-model-model_ant_1")).toBeTruthy();

    // Return to AI Architect view via Back button -> verify unified SINGLE Model dropdown has the new profile selected!
    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-back-btn"));
    const modelSelect = (await within(aiDrawer).findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(screen.queryByLabelText("AI Provider")).toBeNull();
    expect(modelSelect.value).toBe("profile:model_ant_1");

    // Submit proposal -> forwards protocol, model_id, and model_profile_id.
    fireEvent.change(within(aiDrawer).getByLabelText("AI Prompt"), { target: { value: "Add CloudFront CDN" } });
    fireEvent.click(within(aiDrawer).getByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));
    const [, , calledProvider, calledModel, calledOpts] = proposeSpy.mock.calls[0];
    expect(calledProvider).toBe("anthropic_compatible");
    expect(calledModel).toBe("claude-3-7-sonnet-20250219");
    expect(calledOpts?.model_profile_id).toBe("model_ant_1");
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
    expect((await screen.findAllByText(/Reset AWS example/i)).length).toBeGreaterThanOrEqual(1);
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
          document_revision: 1,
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
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Add CloudFront preview" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));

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

  it("opens AI Models from the AI drawer, adds an OpenAI Compatible model, tests card, and deletes it back to Mock", async () => {
    const client = createStubClient(true);
    const savedProfile = {
      id: "model_oai_1",
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible" as const,
      model_id: "deepseek-chat",
      base_url: "https://api.deepseek.com/v1/chat/completions",
      has_api_key: true
    };
    const saveSpy = vi.spyOn(client, "saveSessionModel").mockResolvedValue({
      model: savedProfile,
      models: [savedProfile]
    });
    const testSpy = vi.spyOn(client, "testSessionModel").mockResolvedValue({
      api_version: "1",
      provider: "openai_compatible",
      ok: true,
      status: "connected",
      message: "Endpoint reachable",
      latency_ms: 42
    });
    const deleteSpy = vi.spyOn(client, "deleteSessionModel").mockResolvedValue({
      deleted_id: "model_oai_1",
      models: []
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Open left AI drawer and click the compact "+ Models" button beside the single Model dropdown.
    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));

    const modelsSidebar = await within(aiDrawer).findByTestId("ai-models-sidebar");
    fireEvent.change(within(modelsSidebar).getByLabelText("Provider"), {
      target: { value: "OpenAI Compatible" }
    });
    fireEvent.change(within(modelsSidebar).getByLabelText("Model ID"), {
      target: { value: "deepseek-chat" }
    });
    fireEvent.change(within(modelsSidebar).getByLabelText("API Key"), {
      target: { value: "sk-oai-compat-key" }
    });
    fireEvent.change(within(modelsSidebar).getByLabelText("Base URL"), {
      target: { value: "https://api.deepseek.com/v1/chat/completions" }
    });
    fireEvent.click(within(modelsSidebar).getByTestId("model-form-submit"));

    await waitFor(() =>
      expect(saveSpy).toHaveBeenCalledWith({
        provider_preset: "OpenAI Compatible",
        protocol: "openai_compatible",
        model_id: "deepseek-chat",
        api_key: "sk-oai-compat-key",
        base_url: "https://api.deepseek.com/v1/chat/completions"
      })
    );

    const card = await within(modelsSidebar).findByTestId("session-model-model_oai_1");
    fireEvent.click(within(card).getByRole("button", { name: /Test deepseek-chat/i }));
    await waitFor(() =>
      expect(testSpy).toHaveBeenCalledWith({
        profile_id: "model_oai_1",
        protocol: "openai_compatible",
        model_id: "deepseek-chat",
        base_url: "https://api.deepseek.com/v1/chat/completions"
      })
    );
    const cardTestResult = await within(card).findByTestId("model-card-test-result-model_oai_1");
    expect(cardTestResult.textContent).toContain("42ms");

    // Delete model -> resets active selection back to builtin:mock when returning to AI Architect.
    fireEvent.click(within(card).getByRole("button", { name: /Delete deepseek-chat/i }));
    await waitFor(() => expect(deleteSpy).toHaveBeenCalledWith("model_oai_1"));
    await waitFor(() => expect(screen.queryByTestId("session-model-model_oai_1")).toBeNull());

    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-back-btn"));
    const modelSelect = (await within(aiDrawer).findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(modelSelect.value).toBe("builtin:mock");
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

    // Select node "alb" via Panels menu -> Outline so selection state is active in App.tsx.
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(screen.getByTestId("panel-menu-outline"));
    fireEvent.click(await screen.findByRole("button", { name: /Application LB/i }));

    fireEvent.click(screen.getByTestId("dock-ai"));
    const selPill = await screen.findByTestId("ai-selection-pill");
    expect(selPill.textContent).toContain("Targeting: node alb");

    fireEvent.change(screen.getByLabelText("AI Prompt"), { target: { value: "Add WAF to ALB" } });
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

  it("renders theme-aware AI Architect Copilot drawer (dark/light), supports Ctrl+Enter submit, and toggles API key visibility", async () => {
    const client = createStubClient(true);
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_ctrl_enter",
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
        patch_summary: "Added Redis Cache",
        bullet_lines: ["+ node 'redis'"],
        added_nodes: ["redis"],
        has_destructive_deletes: false
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Default theme in jsdom is dark -> root carries data-theme="dark" and drawer uses token class.
    fireEvent.click(screen.getByTestId("dock-ai"));
    const aside = await screen.findByLabelText("AI Architect Drawer");
    expect(aside.closest("[data-theme]")?.getAttribute("data-theme")).toBe("dark");
    expect(aside.className).toContain("p2a-drawer");
    expect(aside.className).toContain("w-[460px]");

    // Switching to Light updates data-theme token attribute to "light".
    fireEvent.click(screen.getByTestId("dock-tools"));
    fireEvent.click(await screen.findByRole("radio", { name: /^Light$/i }));
    expect(aside.closest("[data-theme]")?.getAttribute("data-theme")).toBe("light");
    fireEvent.click(screen.getByRole("radio", { name: /^System$/i }));
    fireEvent.click(screen.getByTestId("dock-tools"));

    // Clicking a starter prompt card fills the prompt and Ctrl+Enter submits.
    fireEvent.click(screen.getByRole("button", { name: /Add Redis Cache/i }));
    const textarea = screen.getByLabelText("AI Prompt") as HTMLTextAreaElement;
    expect(textarea.value).toContain("ElastiCache Redis");
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));

    // Toggle API key visibility inside AI Models view.
    fireEvent.click(screen.getByTestId("ai-open-models-btn"));
    const modelsSidebar = await screen.findByTestId("ai-models-sidebar");
    const apiKeyInput = within(modelsSidebar).getByLabelText("API Key") as HTMLInputElement;
    expect(apiKeyInput.type).toBe("password");
    fireEvent.click(within(modelsSidebar).getByRole("button", { name: "Reveal secret" }));
    expect(apiKeyInput.type).toBe("text");
    fireEvent.click(within(modelsSidebar).getByRole("button", { name: "Hide secret" }));
    expect(apiKeyInput.type).toBe("password");
  });

  it("allows deleting built-in models (syncing ai-model-select, empty state & submit guard) and restoring them in 1 click", async () => {
    const client = createStubClient(true);
    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));
    const modelsSidebar = await within(aiDrawer).findByTestId("ai-models-sidebar");

    expect(within(modelsSidebar).getByText("Configured Models (2)")).toBeTruthy();
    expect(within(modelsSidebar).getByTestId("model-card-builtin-ollama")).toBeTruthy();

    // Delete built-in Ollama -> removes card, shows feedback, and removes builtin:ollama from ai-model-select.
    fireEvent.click(within(modelsSidebar).getByTestId("delete-model-builtin-ollama"));
    expect(within(modelsSidebar).queryByTestId("model-card-builtin-ollama")).toBeNull();
    expect(within(modelsSidebar).getByText("Configured Models (1)")).toBeTruthy();
    expect(within(modelsSidebar).getByTestId("model-form-message").textContent).toContain(
      'Removed "Ollama (Local — llama3.1:8b)" from configured models.'
    );

    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-back-btn"));
    const modelSelectAfterOllamaDelete = (await within(aiDrawer).findByTestId(
      "ai-model-select"
    )) as HTMLSelectElement;
    expect(
      Array.from(modelSelectAfterOllamaDelete.options).map((o) => o.value)
    ).toEqual(["builtin:mock"]);

    // Delete Mock as well -> 0 models remain, empty state shown, select shows disabled placeholder & submit disabled.
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));
    const modelsSidebarAgain = await within(aiDrawer).findByTestId("ai-models-sidebar");
    fireEvent.click(within(modelsSidebarAgain).getByTestId("delete-model-builtin-mock"));
    expect(within(modelsSidebarAgain).queryByTestId("model-card-builtin-mock")).toBeNull();
    expect(within(modelsSidebarAgain).getByText("Configured Models (0)")).toBeTruthy();
    expect(within(modelsSidebarAgain).getByTestId("configured-models-empty")).toBeTruthy();

    fireEvent.click(within(modelsSidebarAgain).getByTestId("ai-models-back-btn"));
    const emptySelect = (await within(aiDrawer).findByTestId(
      "ai-model-select"
    )) as HTMLSelectElement;
    expect(emptySelect.value).toBe("");
    expect(emptySelect.options[0]?.textContent).toContain("No models — click + Models");
    expect(emptySelect.options[0]?.disabled).toBe(true);
    const submitBtn = within(aiDrawer).getByRole("button", {
      name: /Propose Semantic Patch/i
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    // Click Restore built-ins -> brings both Mock and Ollama back in AI Models and ai-model-select.
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));
    const modelsSidebarRestore = await within(aiDrawer).findByTestId("ai-models-sidebar");
    fireEvent.click(within(modelsSidebarRestore).getByTestId("restore-builtin-models-btn"));
    expect(within(modelsSidebarRestore).getByTestId("model-card-builtin-mock")).toBeTruthy();
    expect(within(modelsSidebarRestore).getByTestId("model-card-builtin-ollama")).toBeTruthy();
    expect(within(modelsSidebarRestore).getByText("Configured Models (2)")).toBeTruthy();

    fireEvent.click(within(modelsSidebarRestore).getByTestId("ai-models-back-btn"));
    const restoredSelect = (await within(aiDrawer).findByTestId(
      "ai-model-select"
    )) as HTMLSelectElement;
    expect(Array.from(restoredSelect.options).map((o) => o.value)).toEqual([
      "builtin:mock",
      "builtin:ollama"
    ]);
    expect(restoredSelect.value).toBe("builtin:mock");
  });

  it("inverts monochrome general icons (Users) on Dark/System mode only, never on Light mode or colorful AWS service icons", async () => {
    const client = createStubClient(true);
    const iconsDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "aws_sample", title: "AWS Sample Architecture" },
      pages: [
        {
          id: "page_main",
          name: "Main",
          topology: {
            containers: [],
            nodes: [
              {
                id: "users_node",
                kind: "service",
                label: "Users",
                catalog_ref: { slug: "users" }
              },
              {
                id: "cf_node",
                kind: "service",
                label: "Amazon CloudFront",
                catalog_ref: { slug: "amazon-cloudfront" }
              }
            ],
            edges: []
          }
        }
      ]
    };
    const iconsLayout: LayoutResult = {
      page_id: "page_main",
      bounds: { x: 0, y: 0, w: 600, h: 300 },
      topology_fingerprint: "sha256:topo-icons",
      full_fingerprint: "sha256:full-icons",
      containers: {},
      nodes: {
        users_node: {
          body_rect: { x: 40, y: 80, w: 64, h: 64 },
          label_rect: { x: 40, y: 150, w: 64, h: 20 },
          label_lines: ["Users"]
        },
        cf_node: {
          body_rect: { x: 220, y: 80, w: 64, h: 64 },
          label_rect: { x: 220, y: 150, w: 64, h: 20 },
          label_lines: ["Amazon CloudFront"]
        }
      },
      edges: {}
    };

    vi.spyOn(client, "searchCatalog").mockResolvedValue({
      api_version: "1",
      asset_mode: "with-assets",
      results: [
        {
          id: "resource:general-icons:users",
          kind: "resource",
          name: "Users",
          slug: "users",
          asset: "icons/resources/general-icons/users.svg"
        },
        {
          id: "service:networking-content-delivery:amazon-cloudfront",
          kind: "service",
          name: "Amazon CloudFront",
          slug: "amazon-cloudfront",
          asset: "icons/services/networking-content-delivery/amazon-cloudfront.svg"
        }
      ]
    });
    vi.spyOn(client, "getLayout").mockResolvedValue({
      api_version: "1",
      document_revision: 1,
      topology_fingerprint: "sha256:topo-icons",
      full_fingerprint: "sha256:full-icons",
      document: iconsDoc,
      validation: { issues: [] },
      layouts: [iconsLayout]
    });
    vi.spyOn(client, "fetchIconDataUrl").mockResolvedValue(
      "data:image/svg+xml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciLz4="
    );

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Default theme is "system" (dark navy canvas): Users general icon inverts; CloudFront never inverts.
    const usersImg = (await screen.findByAltText("Users")) as HTMLImageElement;
    const cfImg = (await screen.findByAltText("Amazon CloudFront")) as HTMLImageElement;
    expect(usersImg.getAttribute("data-icon-inverted")).toBe("true");
    expect(usersImg.className).toContain("brightness-0");
    expect(usersImg.className).toContain("invert");
    expect(cfImg.getAttribute("data-icon-inverted")).toBeNull();
    expect(cfImg.className).not.toContain("invert");

    // Switch to Light mode -> neither Users nor CloudFront inverts.
    fireEvent.click(screen.getByTestId("dock-tools"));
    fireEvent.click(screen.getByRole("radio", { name: /^Light$/i }));
    await waitFor(() => expect(usersImg.getAttribute("data-icon-inverted")).toBeNull());
    expect(usersImg.className).not.toContain("invert");
    expect(cfImg.getAttribute("data-icon-inverted")).toBeNull();

    // Switch to explicit Dark mode -> Users inverts again, CloudFront stays untouched.
    fireEvent.click(screen.getByRole("radio", { name: /^Dark$/i }));
    await waitFor(() => expect(usersImg.getAttribute("data-icon-inverted")).toBe("true"));
    expect(usersImg.className).toContain("brightness-0");
    expect(usersImg.className).toContain("invert");
    expect(cfImg.getAttribute("data-icon-inverted")).toBeNull();
  });

  it("probes attached image pixel dimensions and shows low-resolution amber warning only below 720x500", async () => {
    let mockDims = { width: 640, height: 360 };
    class MockImage {
      naturalWidth = 0;
      naturalHeight = 0;
      onload: (() => void) | null = null;
      set src(_val: string) {
        this.naturalWidth = mockDims.width;
        this.naturalHeight = mockDims.height;
        queueMicrotask(() => this.onload?.());
      }
    }
    vi.stubGlobal("Image", MockImage);

    const client = createStubClient(true);
    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    const fileInput = await screen.findByTestId("ai-image-input");

    // 1. Low-res image (640x360) -> displays dimensions and subtle amber warning.
    const lowResFile = new File([new Uint8Array([137, 80, 78, 71, 1, 2, 3, 4])], "tiny-arch.png", {
      type: "image/png"
    });
    fireEvent.change(fileInput, { target: { files: [lowResFile] } });

    const metaLow = await screen.findByTestId("ai-image-meta");
    await waitFor(() => expect(metaLow.textContent).toContain("640×360"));
    const warn = await screen.findByTestId("ai-image-lowres-warning");
    expect(warn.textContent).toContain("Low-resolution image (640×360)");

    // 2. Sharp high-res image (1280x720) -> displays dimensions and hides warning.
    mockDims = { width: 1280, height: 720 };
    const hiResFile = new File(
      [new Uint8Array([137, 80, 78, 71, 5, 6, 7, 8, 9, 10])],
      "hd-arch.png",
      { type: "image/png" }
    );
    fireEvent.change(fileInput, { target: { files: [hiResFile] } });

    await waitFor(() =>
      expect(screen.getByTestId("ai-image-meta").textContent).toContain("1280×720")
    );
    expect(screen.queryByTestId("ai-image-lowres-warning")).toBeNull();
  });

  it("switches IaC target format between Terraform HCL, CloudFormation, and AWS CDK (TS) in TerraformView", async () => {
    const client = createStubClient(true);
    const tfSpy = vi.spyOn(client, "getTerraformBundle").mockResolvedValue({
      provenance: {
        generator_version: "p2a-iac/1",
        document_id: "aws_sample",
        document_revision: 1,
        page_id: "page_main",
        topology_fingerprint: "sha256:topo-1",
        catalog_content_hash: "sha256:cat"
      },
      files: { "main.tf": 'resource "aws_vpc" "vpc_1" {}\n' },
      mapped_resources: ["aws_vpc.vpc_1"],
      unmapped_ids: [],
      warnings: [],
      requires_approval: true
    });
    const iacSpy = vi
      .spyOn(client, "getIacBundle")
      .mockImplementation(async (_docId, format): Promise<TerraformBundle> => {
      if (format === "cloudformation") {
        return {
          provenance: {
            generator_version: "p2a-iac/1",
            document_id: "aws_sample",
            document_revision: 1,
            page_id: "page_main",
            topology_fingerprint: "sha256:topo-1",
            catalog_content_hash: "sha256:cat"
          },
          files: {
            "template.yaml": "AWSTemplateFormatVersion: '2010-09-09'\nResources: {}\n"
          },
          mapped_resources: ["AWS::EC2::VPC.ResVpc1"],
          unmapped_ids: [],
          warnings: [],
          requires_approval: true
        };
      }
      return {
        provenance: {
          generator_version: "p2a-iac/1",
          document_id: "aws_sample",
          document_revision: 1,
          page_id: "page_main",
          topology_fingerprint: "sha256:topo-1",
          catalog_content_hash: "sha256:cat"
        },
        files: {
          "lib/architecture-stack.ts": "import * as cdk from 'aws-cdk-lib';\n",
          "bin/app.ts": "new cdk.App();\n"
        },
        mapped_resources: ["ec2.Vpc.vpc1"],
        unmapped_ids: [],
        warnings: [],
        requires_approval: true
      };
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Terraform/i }));
    expect(await screen.findByText(/resource "aws_vpc" "vpc_1"/)).toBeTruthy();
    expect(tfSpy).toHaveBeenCalledWith("aws_sample");

    // Switch to CloudFormation YAML
    fireEvent.click(screen.getByTestId("iac-format-cloudformation"));
    await waitFor(() => expect(iacSpy).toHaveBeenCalledWith("aws_sample", "cloudformation"));
    expect(await screen.findByText(/AWSTemplateFormatVersion: '2010-09-09'/)).toBeTruthy();
    expect(screen.getByRole("button", { name: /Download template\.yaml/i })).toBeTruthy();

    // Switch to AWS CDK (TS) and switch file tabs
    fireEvent.click(screen.getByTestId("iac-format-cdk"));
    await waitFor(() => expect(iacSpy).toHaveBeenCalledWith("aws_sample", "cdk"));
    expect(await screen.findByText(/import \* as cdk from 'aws-cdk-lib';/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "bin/app.ts" }));
    expect(await screen.findByText(/new cdk\.App\(\);/)).toBeTruthy();
  });

  it("previews Well-Architected 1-click Auto-Fix on Canvas Preview Overlay with Cost Delta and commits only on Approve & Commit", async () => {
    const client = createStubClient(true);
    const fixedDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      pages: [
        {
          ...MOCK_DOC.pages[0],
          topology: {
            ...MOCK_DOC.pages[0].topology,
            nodes: [
              {
                ...MOCK_DOC.pages[0].topology.nodes[0],
                label: "Application LB (TLS)"
              }
            ]
          }
        }
      ]
    };

    vi.spyOn(client, "getReview").mockResolvedValue({
      document_id: "aws_sample",
      document_revision: 1,
      bundle: {
        review: {
          engine_version: "wa/1",
          ruleset_version: "wa-rules/1",
          ruleset_hash: "sha256:rules12345678901234567890",
          document_id: "aws_sample",
          document_revision: 1,
          topology_fingerprint: "sha256:topo-1",
          strict_guardrails: false,
          guardrail_passed: false,
          summary: {
            total_findings: 2,
            open_count: 2,
            unknown_count: 0,
            waived_count: 0,
            expired_waivers_count: 0,
            not_applicable_count: 0,
            blocking_guardrails: 1,
            by_severity: { high: 1, medium: 1 },
            by_pillar: { security: 1, cost_optimization: 1 }
          },
          findings: [
            {
              finding_id: "finding_tls_alb",
              rule_id: "SEC-TLS-MISSING-001",
              pillar: "security",
              severity: "high",
              status: "open",
              affected_ids: ["alb"],
              title: "Enable HTTPS/TLS in transit on ALB",
              rationale: "ALB lacks HTTPS enforcement",
              evidence: [],
              remediation: [{ step: "Enable HTTPS only", target_id: "alb" }],
              confidence: "high",
              source_fingerprint: "sha256:topo-1",
              rule_version: "1",
              autofix_available: true
            },
            {
              finding_id: "finding_unpriced",
              rule_id: "COST-UNKNOWN-PRICING-001",
              pillar: "cost_optimization",
              severity: "medium",
              status: "open",
              affected_ids: [],
              title: "Unpriced resource",
              rationale: "Missing pricing metadata",
              evidence: [],
              remediation: [],
              confidence: "low",
              source_fingerprint: "sha256:topo-1",
              rule_version: "1",
              autofix_available: false
            }
          ]
        },
        pricing: {
          engine_version: "p2a-pricing/1",
          price_source: "offline",
          effective_date: "2026-12-01",
          ttl_days: 30,
          confidence: "estimate",
          currency: "USD",
          region: "us-east-1",
          document_id: "aws_sample",
          document_revision: 1,
          topology_fingerprint: "sha256:topo-1",
          line_items: [],
          totals_by_container: {},
          total_monthly_usd_min: 18,
          total_monthly_usd_est: 24,
          total_monthly_usd_max: 35,
          unpriced_node_ids: []
        },
        markdown_report: "# Review"
      }
    });
    vi.spyOn(client, "validateIac").mockResolvedValue({
      document_id: "aws_sample",
      files_validated: 1,
      report: {
        valid: true,
        mode: "offline",
        files_hashes: {},
        block_count: 1,
        resource_addresses: ["aws_vpc.vpc_1"],
        diagnostics: []
      }
    });
    const previewSpy = vi.spyOn(client, "previewFindingAutofix").mockResolvedValue({
      document_id: "aws_sample",
      document_revision: 1,
      proposal_id: "prop_autofix_tls",
      auto_fix: {
        finding_id: "finding_tls_alb",
        rule_id: "SEC-TLS-MISSING-001",
        patch: {
          target_page_id: "page_main",
          base_topology_fingerprint: "sha256:topo-1",
          summary: "Enable TLS/HTTPS on alb",
          operations: [{ op: "update_node", id: "alb", changes: {} }]
        },
        summary: "Enable TLS/HTTPS on alb",
        rationale: "Enforces encrypted transport",
        requires_approval: true
      },
      proposed_document: fixedDoc,
      guardrail_preview: {
        committed: false,
        proposed_review: {
          engine_version: "wa/1",
          ruleset_version: "wa-rules/1",
          ruleset_hash: "sha256:rules",
          document_id: "aws_sample",
          document_revision: 1,
          topology_fingerprint: "sha256:topo-2",
          strict_guardrails: true,
          guardrail_passed: true,
          summary: {
            total_findings: 0,
            open_count: 0,
            unknown_count: 0,
            waived_count: 0,
            expired_waivers_count: 0,
            not_applicable_count: 0,
            blocking_guardrails: 0,
            by_severity: {},
            by_pillar: {}
          },
          findings: []
        },
        cost_delta: {
          before_estimate: {} as never,
          proposed_estimate: {} as never,
          delta_monthly_usd: 15.5,
          percentage_delta: 64.58,
          assumptions_changed: []
        },
        iac_proposal: {}
      },
      after_layout: {
        validation: { issues: [] },
        layouts: [MOCK_LAYOUT]
      },
      edit_gate_fingerprint: "sha256:topo-1",
      committed: false
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal").mockResolvedValue({
      document: { ...fixedDoc, document_revision: 2 },
      version: {
        version_id: "ver_fix",
        document_revision: 2,
        actor: "web-user",
        summary: "Enable TLS/HTTPS on alb",
        created_at_epoch_secs: 1700000500
      }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Findings/i }));

    const previewBtn = await screen.findByTestId("preview-fix-finding_tls_alb");
    expect(previewBtn.textContent).toContain("Preview Fix");
    expect(screen.queryByTestId("preview-fix-finding_unpriced")).toBeNull();

    // First click -> previews on canvas with Cost Delta, zero auto-commit; Discard exits cleanly.
    fireEvent.click(previewBtn);
    await waitFor(() => expect(previewSpy).toHaveBeenCalledWith("aws_sample", "finding_tls_alb"));
    expect(commitSpy).not.toHaveBeenCalled();

    const banner = await screen.findByTestId("canvas-preview-banner");
    expect(banner.textContent).toContain("+$15.50/mo");
    expect(banner.textContent).toContain("Enable TLS/HTTPS on alb");

    fireEvent.click(within(banner).getByRole("button", { name: /^Discard$/i }));
    await waitFor(() => expect(screen.queryByTestId("canvas-preview-banner")).toBeNull());
    expect(commitSpy).not.toHaveBeenCalled();

    // Second click -> Approve & Commit calls /ai/commit via commitAiProposal.
    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Findings/i }));
    fireEvent.click(await screen.findByTestId("preview-fix-finding_tls_alb"));
    const banner2 = await screen.findByTestId("canvas-preview-banner");
    fireEvent.click(within(banner2).getByRole("button", { name: /Approve & Commit/i }));

    await waitFor(() => expect(commitSpy).toHaveBeenCalledTimes(1));
    expect(commitSpy.mock.calls[0]?.[0]).toBe("aws_sample");
    expect(commitSpy.mock.calls[0]?.[1]).toMatchObject({
      proposal_id: "prop_autofix_tls",
      provenance: {
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1"
      }
    });
  });

  it("FindingsWorkbenchView displays Cost Delta badge inline after clicking Preview Fix", async () => {
    const client = createStubClient(true);
    vi.spyOn(client, "getReview").mockResolvedValue({
      document_id: "aws_sample",
      document_revision: 1,
      bundle: {
        review: {
          engine_version: "wa/1",
          ruleset_version: "wa-rules/1",
          ruleset_hash: "sha256:rules12345678901234567890",
          document_id: "aws_sample",
          document_revision: 1,
          topology_fingerprint: "sha256:topo-1",
          strict_guardrails: false,
          guardrail_passed: false,
          summary: {
            total_findings: 1,
            open_count: 1,
            unknown_count: 0,
            waived_count: 0,
            expired_waivers_count: 0,
            not_applicable_count: 0,
            blocking_guardrails: 1,
            by_severity: { high: 1 },
            by_pillar: { reliability: 1 }
          },
          findings: [
            {
              finding_id: "finding_rel_1",
              rule_id: "REL-MULTI-AZ-MISSING-001",
              pillar: "reliability",
              severity: "high",
              status: "open",
              affected_ids: ["db"],
              title: "Enable Multi-AZ",
              rationale: "Single-AZ DB",
              evidence: [],
              remediation: [],
              confidence: "high",
              source_fingerprint: "sha256:topo-1",
              rule_version: "1",
              autofix_available: true
            }
          ]
        },
        pricing: {
          engine_version: "p2a-pricing/1",
          price_source: "offline",
          effective_date: "2026-12-01",
          ttl_days: 30,
          confidence: "estimate",
          currency: "USD",
          region: "us-east-1",
          document_id: "aws_sample",
          document_revision: 1,
          topology_fingerprint: "sha256:topo-1",
          line_items: [],
          totals_by_container: {},
          total_monthly_usd_min: 18,
          total_monthly_usd_est: 24,
          total_monthly_usd_max: 35,
          unpriced_node_ids: []
        },
        markdown_report: "# Review"
      }
    });
    vi.spyOn(client, "validateIac").mockResolvedValue({
      document_id: "aws_sample",
      files_validated: 1,
      report: {
        valid: true,
        mode: "offline",
        files_hashes: {},
        block_count: 1,
        resource_addresses: [],
        diagnostics: []
      }
    });
    vi.spyOn(client, "previewFindingAutofix").mockResolvedValue({
      auto_fix: {
        finding_id: "finding_rel_1",
        rule_id: "REL-MULTI-AZ-MISSING-001",
        patch: {
          target_page_id: "page_main",
          base_topology_fingerprint: "sha256:topo-1",
          summary: "Enable Multi-AZ",
          operations: []
        },
        summary: "Enable Multi-AZ",
        rationale: "Improves HA",
        requires_approval: true
      },
      proposed_document: MOCK_DOC,
      guardrail_preview: {
        committed: false,
        proposed_review: {} as never,
        cost_delta: {
          before_estimate: {} as never,
          proposed_estimate: {} as never,
          delta_monthly_usd: -5,
          percentage_delta: -10,
          assumptions_changed: []
        },
        iac_proposal: {}
      },
      after_layout: { validation: { issues: [] }, layouts: [MOCK_LAYOUT] },
      edit_gate_fingerprint: "sha256:topo-1",
      committed: false
    });

    render(
      <FindingsWorkbenchView
        api={client}
        docId="aws_sample"
        onHighlightAffected={() => undefined}
        onJumpToCanvas={() => undefined}
      />
    );

    fireEvent.click(await screen.findByTestId("preview-fix-finding_rel_1"));
    const badge = await screen.findByTestId("autofix-cost-delta-finding_rel_1");
    expect(badge.textContent).toContain("-$5.00/mo");
  });

  it("loads persisted redacted SQLite AI chat history for activeDocId and deletes it on Clear click", async () => {
    const client = createStubClient(true);
    const listChatSpy = vi.spyOn(client, "listChatMessages").mockResolvedValue([
      {
        message_id: "msg_u1",
        document_id: "aws_sample",
        role: "user",
        content_redacted: "Add WAF [REDACTED_SECRET]",
        proposal_id: "prop_1",
        model_id: "mock-v1",
        created_at: 1700000100
      },
      {
        message_id: "msg_a1",
        document_id: "aws_sample",
        role: "assistant",
        content_redacted: "Added AWS WAF in front of ALB",
        proposal_id: "prop_1",
        model_id: "mock-v1",
        created_at: 1700000101
      }
    ]);
    const clearChatSpy = vi.spyOn(client, "clearChatMessages").mockResolvedValue({
      document_id: "aws_sample",
      cleared: 2
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    await waitFor(() => expect(listChatSpy).toHaveBeenCalledWith("aws_sample"));

    fireEvent.click(screen.getByTestId("dock-ai"));
    const historyEl = await screen.findByTestId("ai-chat-history");
    expect(historyEl.textContent).toContain("Add WAF [REDACTED_SECRET]");
    expect(historyEl.textContent).toContain("Added AWS WAF in front of ALB");

    fireEvent.click(screen.getByTestId("ai-clear-history-btn"));
    await waitFor(() => expect(clearChatSpy).toHaveBeenCalledWith("aws_sample"));
    await waitFor(() => expect(screen.queryByTestId("ai-chat-history")).toBeNull());
  });

  it("supports multi-page creation, switching via getLayout(docId, pageId), renaming, and deletion in App", async () => {
    const client = createStubClient(true);
    const page2: ArchitectureDocument["pages"][number] = {
      id: "page_2",
      name: "Page 2",
      topology: { containers: [], nodes: [], edges: [] }
    };
    const docWith2Pages: ArchitectureDocument = {
      ...MOCK_DOC,
      document_revision: 2,
      pages: [MOCK_DOC.pages[0], page2]
    };
    const layout2: LayoutResult = {
      page_id: "page_2",
      bounds: { x: 0, y: 0, w: 400, h: 300 },
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      containers: {},
      nodes: {},
      edges: {}
    };

    const addPageSpy = vi.spyOn(client, "addPage").mockResolvedValue({
      page_id: "page_2",
      document: docWith2Pages,
      document_revision: 2,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: {
        id: "aws_sample",
        title: "AWS Sample Architecture",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-2",
        full_fingerprint: "sha256:full-2"
      },
      version: {
        version_id: "ver_p2",
        document_revision: 2,
        actor: "web-user",
        summary: "Add page 'Page 2'",
        created_at_epoch_secs: 1700000200
      },
      layouts: [MOCK_LAYOUT, layout2]
    });
    const getLayoutSpy = vi.spyOn(client, "getLayout").mockImplementation(async (_docId, pageId) => ({
      api_version: "1",
      document_revision: pageId === "page_2" ? 2 : 1,
      topology_fingerprint: pageId === "page_2" ? "sha256:topo-2" : "sha256:topo-1",
      full_fingerprint: pageId === "page_2" ? "sha256:full-2" : "sha256:full-1",
      document: pageId === "page_2" ? docWith2Pages : MOCK_DOC,
      validation: { issues: [] },
      layouts: [pageId === "page_2" ? layout2 : MOCK_LAYOUT]
    }));

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    const addBtn = await screen.findByTestId("page-add-btn");
    fireEvent.click(addBtn);
    await waitFor(() => expect(addPageSpy).toHaveBeenCalledWith("aws_sample", 1, "Page 2", undefined));
    expect(await screen.findByTestId("page-tab-page_2")).toBeTruthy();

    fireEvent.click(screen.getByTestId("page-tab-page_main"));
    await waitFor(() => expect(getLayoutSpy).toHaveBeenCalledWith("aws_sample", "page_main"));
  });

  it("cancels in-flight AI proposal via Stop button without committing and resets state cleanly (WL-1)", async () => {
    const client = createStubClient(true);
    let capturedSignal: AbortSignal | undefined;
    const commitSpy = vi.spyOn(client, "commitAiProposal");
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockImplementation(
      (_docId, _prompt, _provider, _model, opts) =>
        new Promise((_resolve, reject) => {
          capturedSignal = opts?.signal;
          opts?.signal?.addEventListener("abort", () => {
            reject(new ApiClientError(499, "REQUEST_CANCELLED", "Request cancelled by user"));
          });
        })
    );

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.change(await within(aiDrawer).findByLabelText("AI Prompt"), { target: { value: "Cancel test" } });
    fireEvent.click(within(aiDrawer).getByText("Propose Semantic Patch"));

    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));
    expect(capturedSignal).toBeDefined();
    expect(capturedSignal?.aborted).toBe(false);

    // Stop button renders while busy and duplicate submit is blocked.
    const cancelBtn = await within(aiDrawer).findByTestId("ai-cancel-btn");
    expect(cancelBtn.textContent).toBe("Stop");
    const promptInput = within(aiDrawer).getByLabelText("AI Prompt");
    fireEvent.keyDown(promptInput, { key: "Enter", ctrlKey: true });
    expect(proposeSpy).toHaveBeenCalledTimes(1);

    fireEvent.click(cancelBtn);

    await waitFor(() => expect(screen.getAllByText(/AI request cancelled\./).length).toBeGreaterThanOrEqual(1));
    expect(capturedSignal?.aborted).toBe(true);
    expect(commitSpy).not.toHaveBeenCalled();
    expect(screen.queryByTestId("ai-proposal-card")).toBeNull();
    expect(within(aiDrawer).queryByTestId("ai-cancel-btn")).toBeNull();
  });

  it("resolves activePageId on Page 2 and Page 3 in CatalogSidebar Outline and PropertiesPanel without falling back to page 1 (WL-1)", async () => {
    const client = createStubClient(true);
    const doc3Pages: ArchitectureDocument = {
      ...MOCK_DOC,
      document_revision: 3,
      pages: [
        MOCK_DOC.pages[0],
        {
          id: "page_2",
          name: "Async Workers",
          topology: {
            containers: [{ id: "vpc_p2", kind: "vpc", label: "Worker VPC" }],
            nodes: [
              {
                id: "worker_p2",
                kind: "aws_service",
                label: "Page2 Worker",
                parent: "vpc_p2",
                catalog_ref: { slug: "lambda" }
              }
            ],
            edges: []
          }
        },
        {
          id: "page_3",
          name: "Data Tier",
          topology: {
            containers: [],
            nodes: [
              {
                id: "db_p3",
                kind: "aws_service",
                label: "Page3 Database",
                catalog_ref: { slug: "rds" }
              }
            ],
            edges: []
          }
        }
      ]
    };
    const layout2: LayoutResult = {
      page_id: "page_2",
      bounds: { x: 0, y: 0, w: 500, h: 400 },
      topology_fingerprint: "sha256:topo-p2",
      full_fingerprint: "sha256:full-p2",
      containers: {
        vpc_p2: {
          outer_rect: { x: 20, y: 20, w: 300, h: 200 },
          header_rect: { x: 20, y: 20, w: 300, h: 28 },
          content_rect: { x: 32, y: 56, w: 276, h: 152 }
        }
      },
      nodes: {
        worker_p2: {
          body_rect: { x: 80, y: 80, w: 64, h: 64 },
          label_rect: { x: 70, y: 150, w: 84, h: 18 },
          label_lines: ["Page2 Worker"]
        }
      },
      edges: {}
    };
    const layout3: LayoutResult = {
      page_id: "page_3",
      bounds: { x: 0, y: 0, w: 500, h: 400 },
      topology_fingerprint: "sha256:topo-p3",
      full_fingerprint: "sha256:full-p3",
      containers: {},
      nodes: {
        db_p3: {
          body_rect: { x: 100, y: 100, w: 64, h: 64 },
          label_rect: { x: 90, y: 170, w: 84, h: 18 },
          label_lines: ["Page3 Database"]
        }
      },
      edges: {}
    };

    vi.spyOn(client, "getLayout").mockImplementation(async (_docId, pageId) => {
      const selectedLayout =
        pageId === "page_2" ? layout2 : pageId === "page_3" ? layout3 : MOCK_LAYOUT;
      return {
        api_version: "1",
        document_revision: 3,
        topology_fingerprint: selectedLayout.topology_fingerprint,
        full_fingerprint: selectedLayout.full_fingerprint,
        document: doc3Pages,
        validation: { issues: [] },
        layouts: [selectedLayout]
      };
    });

    const patchSpy = vi.spyOn(client, "applyTopologyPatch").mockImplementation(async (_id, req) => ({
      document: doc3Pages,
      topology_fingerprint:
        req.patch.target_page_id === "page_3" ? "sha256:topo-p3-v2" : "sha256:topo-p2-v2",
      full_fingerprint:
        req.patch.target_page_id === "page_3" ? "sha256:full-p3-v2" : "sha256:full-p2-v2",
      summary: {
        id: "aws_sample",
        title: "AWS Sample Architecture",
        document_revision: 4,
        topology_fingerprint: "sha256:topo-p2-v2",
        full_fingerprint: "sha256:full-p2-v2"
      },
      version: {
        version_id: "ver_p_edit",
        document_revision: 4,
        actor: "web-user",
        summary: "Edited multi-page node",
        created_at_epoch_secs: 1700000300
      },
      validation: { issues: [] },
      layouts: [req.patch.target_page_id === "page_3" ? layout3 : layout2]
    }));

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Switch to Page 2, inspect Panels -> Outline, select worker_p2, edit label in PropertiesPanel.
    fireEvent.click(await screen.findByTestId("page-tab-page_2"));
    await waitFor(() => expect(screen.queryByTestId("dock-panel")).toBeTruthy());
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(screen.getByTestId("panel-menu-outline"));

    const outlineDrawer = await screen.findByLabelText("AWS Catalog and Outline Drawer");
    expect(await within(outlineDrawer).findByText("Page2 Worker")).toBeTruthy();
    expect(within(outlineDrawer).queryByText("Application LB")).toBeNull();

    fireEvent.click(within(outlineDrawer).getByRole("button", { name: /Page2 Worker/i }));
    const inspector = await screen.findByLabelText("Properties Inspector Drawer");
    const labelInput = within(inspector).getByLabelText("Label") as HTMLInputElement;
    expect(labelInput.value).toBe("Page2 Worker");
    fireEvent.change(labelInput, { target: { value: "Page2 Worker Updated" } });
    fireEvent.click(within(inspector).getByRole("button", { name: /Save/i }));

    await waitFor(() => expect(patchSpy).toHaveBeenCalledTimes(1));
    expect(patchSpy.mock.calls[0]?.[1].patch.target_page_id).toBe("page_2");
    expect(patchSpy.mock.calls[0]?.[1].patch.operations[0]).toMatchObject({
      op: "update_node",
      id: "worker_p2",
      changes: { label: "Page2 Worker Updated" }
    });

    // Switch to Page 3, inspect Outline, select db_p3, edit label in PropertiesPanel.
    fireEvent.click(screen.getByTestId("page-tab-page_3"));
    expect(await within(outlineDrawer).findByText("Page3 Database")).toBeTruthy();
    expect(within(outlineDrawer).queryByText("Page2 Worker")).toBeNull();

    fireEvent.click(within(outlineDrawer).getByRole("button", { name: /Page3 Database/i }));
    const inspectorP3 = await screen.findByLabelText("Properties Inspector Drawer");
    const labelInputP3 = within(inspectorP3).getByLabelText("Label") as HTMLInputElement;
    expect(labelInputP3.value).toBe("Page3 Database");
    fireEvent.change(labelInputP3, { target: { value: "Page3 DB Primary" } });
    fireEvent.click(within(inspectorP3).getByRole("button", { name: /Save/i }));

    await waitFor(() => expect(patchSpy).toHaveBeenCalledTimes(2));
    expect(patchSpy.mock.calls[1]?.[1].patch.target_page_id).toBe("page_3");
    expect(patchSpy.mock.calls[1]?.[1].patch.operations[0]).toMatchObject({
      op: "update_node",
      id: "db_p3",
      changes: { label: "Page3 DB Primary" }
    });
  });

  it("renders explicit PAGE_NOT_FOUND notice instead of falling back to page 1 when activePageId is missing (WL-1)", () => {
    const client = createStubClient(true);
    const onUpdateNode = vi.fn();

    const { rerender } = render(
      <PropertiesPanel
        document={MOCK_DOC}
        activePageId="page_missing"
        selected={{ type: "node", id: "alb" }}
        busy={false}
        onClose={() => undefined}
        onUpdateNode={onUpdateNode}
        onUpdateContainer={() => undefined}
        onDelete={() => undefined}
      />
    );
    expect(screen.getByTestId("properties-page-not-found").textContent).toContain("PAGE_NOT_FOUND");
    expect(screen.queryByLabelText("Label")).toBeNull();
    expect(onUpdateNode).not.toHaveBeenCalled();

    rerender(
      <CatalogSidebar
        api={client}
        document={MOCK_DOC}
        activePageId="page_missing"
        selected={null}
        busy={false}
        resolvedTheme="light"
        activeTab="outline"
        onAddCatalogService={() => undefined}
        onSelect={() => undefined}
      />
    );
    expect(screen.getByTestId("outline-page-not-found").textContent).toContain("PAGE_NOT_FOUND");
    expect(screen.queryByText("Application LB")).toBeNull();
  });

  it("loads discovery targets/profiles on mount, enforces zero-secret aws-live UI, displays scan details, and gates approval on requires_approval (B4-1B)", async () => {
    const client = createStubClient(true);
    const getTargetsSpy = vi.spyOn(client, "getDiscoveryTargets").mockResolvedValue({
      api_version: "v1",
      targets: [
        {
          target: "aws-live",
          kind: "aws_live",
          available: true,
          supports_local: false,
          capabilities: { ec2: { can_discover: true, can_deploy: false } }
        },
        { target: "mock", kind: "mock", available: true, supports_local: true, capabilities: {} },
        {
          target: "ministack",
          kind: "ministack",
          available: true,
          supports_local: true,
          capabilities: {}
        },
        {
          target: "ministack-live",
          kind: "ministack",
          available: true,
          supports_local: true,
          capabilities: {}
        }
      ],
      aws_profiles: ["p2a-readonly", "sandbox"],
      credential_source: "shared_credentials_file",
      redacted_status: "ok"
    });
    const runPreviewSpy = vi.spyOn(client, "runDiscoveryPreview").mockResolvedValue({
      api_version: "v1",
      scan_id: "scan-aws-001",
      truncated_at_limit: true,
      capabilities_snapshot: { ec2: { can_discover: true } },
      provenance: {
        scan_id: "scan-aws-001",
        target_kind: "aws_live",
        region: "us-east-1",
        truncated_at_limit: true
      },
      merge_summary: { added_nodes: 2, updated_nodes: 0, preserved_pins: 0, added_containers: 1 },
      unknown_resource_ids: ["arn:aws:unknown:us-east-1:123:res/1"],
      partial_failures: [{ service: "ecs", message: "AccessDenied on ecs:ListClusters" }],
      validation: { issues: [] },
      proposed_document: MOCK_DOC,
      requires_approval: true
    });
    const onApprove = vi.fn().mockResolvedValue(undefined);

    const { container } = render(
      <DiscoveryWorkbenchView api={client} activeDocId="aws_sample" onApproveDiscoveredDoc={onApprove} />
    );
    await waitFor(() => expect(getTargetsSpy).toHaveBeenCalledTimes(1));

    const targetSelect = screen.getByTestId("discovery-target-select") as HTMLSelectElement;
    fireEvent.change(targetSelect, { target: { value: "aws-live" } });

    expect(screen.getByTestId("aws-readonly-badge").textContent).toContain("Read-Only ($0)");
    expect(screen.getByTestId("discovery-credential-status").textContent).toContain(
      "shared_credentials_file"
    );
    const profileSelect = screen.getByTestId("discovery-profile-select") as HTMLSelectElement;
    expect(Array.from(profileSelect.options).map((o) => o.value)).toEqual([
      "p2a-readonly",
      "sandbox"
    ]);
    // Zero secret key / access key / session token inputs rendered.
    expect(container.querySelectorAll('input[type="password"]').length).toBe(0);
    expect(screen.queryByLabelText(/Access Key|Secret Key|Session Token/i)).toBeNull();

    fireEvent.click(screen.getByTestId("discovery-run-btn"));
    await waitFor(() => expect(runPreviewSpy).toHaveBeenCalledTimes(1));
    expect(runPreviewSpy).toHaveBeenCalledWith(
      expect.objectContaining({ target: "aws-live", profile: "p2a-readonly", region: "us-east-1" })
    );
    expect(onApprove).not.toHaveBeenCalled();

    expect(screen.getByTestId("discovery-scan-id").textContent).toBe("scan-aws-001");
    expect(screen.getByTestId("discovery-truncated-badge")).toBeTruthy();
    expect(screen.getByTestId("discovery-partial-failures").textContent).toContain(
      "ecs: AccessDenied on ecs:ListClusters"
    );
    expect(screen.getByTestId("discovery-unknown-resources").textContent).toContain(
      "arn:aws:unknown:us-east-1:123:res/1"
    );

    const approveBtn = screen.getByTestId("discovery-approve-btn") as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(false);
    fireEvent.click(approveBtn);
    await waitFor(() => expect(onApprove).toHaveBeenCalledWith(MOCK_DOC));
  });

  it("disables unavailable aws-live option with unavailable_reason and disables approve when requires_approval is false (B4-1B)", async () => {
    const client = createStubClient(true);
    vi.spyOn(client, "getDiscoveryTargets").mockResolvedValue({
      api_version: "v1",
      targets: [
        {
          target: "aws-live",
          kind: "aws_live",
          available: false,
          supports_local: false,
          capabilities: {},
          unavailable_reason: "aws-live requires --features aws-live"
        },
        { target: "mock", kind: "mock", available: true, supports_local: true, capabilities: {} }
      ],
      aws_profiles: [],
      credential_source: "unavailable",
      redacted_status: "missing"
    });
    vi.spyOn(client, "runDiscoveryPreview").mockResolvedValue({
      api_version: "v1",
      scan_id: "scan-mock-1",
      provenance: { scan_id: "scan-mock-1" },
      merge_summary: {},
      unknown_resource_ids: [],
      partial_failures: [],
      validation: { issues: [] },
      proposed_document: MOCK_DOC,
      requires_approval: false
    });

    render(
      <DiscoveryWorkbenchView
        api={client}
        activeDocId=""
        onApproveDiscoveredDoc={vi.fn().mockResolvedValue(undefined)}
      />
    );

    const reasonEl = await screen.findByTestId("discovery-unavailable-reason");
    expect(reasonEl.textContent).toContain("aws-live requires --features aws-live");
    const targetSelect = screen.getByTestId("discovery-target-select") as HTMLSelectElement;
    const awsOpt = Array.from(targetSelect.options).find((o) => o.value === "aws-live");
    expect(awsOpt?.disabled).toBe(true);

    fireEvent.click(screen.getByTestId("discovery-run-btn"));
    const approveBtn = (await screen.findByTestId("discovery-approve-btn")) as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(true);
  });

  it("auto-selects persisted profile on load ONLY when has_api_key is true (WL-2)", async () => {
    const clientNoKey = createStubClient(true);
    vi.spyOn(clientNoKey, "listSessionModels").mockResolvedValue([
      {
        id: "m_unkeyed",
        provider_preset: "OpenAI",
        protocol: "openai",
        model_id: "gpt-4o-mini",
        has_api_key: false,
        storage_mode: "memory"
      }
    ]);

    const { unmount } = render(<App client={clientNoKey} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("dock-ai"));
    const selectNoKey = (await screen.findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(selectNoKey.value).toBe("builtin:mock");
    unmount();

    const clientKeyed = createStubClient(true);
    vi.spyOn(clientKeyed, "listSessionModels").mockResolvedValue([
      {
        id: "m_unkeyed",
        provider_preset: "OpenAI",
        protocol: "openai",
        model_id: "gpt-4o-mini",
        has_api_key: false,
        storage_mode: "memory"
      },
      {
        id: "m_keyring",
        provider_preset: "OpenAI",
        protocol: "openai",
        model_id: "gpt-4o",
        has_api_key: true,
        storage_mode: "keyring"
      }
    ]);

    render(<App client={clientKeyed} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("dock-ai"));
    const selectKeyed = (await screen.findByTestId("ai-model-select")) as HTMLSelectElement;
    await waitFor(() => expect(selectKeyed.value).toBe("profile:m_keyring"));
  });

  it("renders storage_mode badges and supports Edit without re-entering key, Replace Key, and Delete Key (WL-2)", async () => {
    const storageSpy = { getItem: vi.fn(), setItem: vi.fn(), removeItem: vi.fn() };
    vi.stubGlobal("localStorage", storageSpy);

    const client = createStubClient(true);
    const keyringProfile = {
      id: "m_kr",
      provider_preset: "OpenAI",
      protocol: "openai" as const,
      model_id: "gpt-4o",
      base_url: "https://api.openai.com/v1/chat/completions",
      has_api_key: true,
      storage_mode: "keyring" as const
    };
    const memoryProfile = {
      id: "m_mem",
      provider_preset: "OpenAI Compatible",
      protocol: "openai_compatible" as const,
      model_id: "local-vllm",
      base_url: "http://127.0.0.1:8000/v1/chat/completions",
      has_api_key: false,
      storage_mode: "memory" as const
    };
    vi.spyOn(client, "listSessionModels").mockResolvedValue([keyringProfile, memoryProfile]);
    const saveSpy = vi
      .spyOn(client, "saveSessionModel")
      .mockImplementation(async (input) => {
        const updated = {
          ...keyringProfile,
          model_id: input.model_id,
          has_api_key: input.clear_api_key ? false : true
        };
        return { model: updated, models: [updated, memoryProfile] };
      });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(within(aiDrawer).getByTestId("ai-open-models-btn"));

    const sidebar = await within(aiDrawer).findByTestId("ai-models-sidebar");
    expect((await within(sidebar).findByTestId("model-storage-badge-m_kr")).textContent).toBe(
      "Saved (OS Keyring)"
    );
    expect(within(sidebar).getByTestId("model-storage-badge-m_mem").textContent).toBe(
      "Session RAM-only"
    );

    // Edit metadata without re-entering API key -> api_key omitted.
    fireEvent.click(within(sidebar).getByTestId("edit-model-m_kr"));
    expect(within(sidebar).getByTestId("model-form-stored-key-row").textContent).toContain(
      "Stored key preserved"
    );
    fireEvent.change(within(sidebar).getByTestId("model-id-input"), {
      target: { value: "gpt-4.1" }
    });
    fireEvent.click(within(sidebar).getByTestId("model-form-submit"));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(1));
    expect(saveSpy.mock.calls[0]?.[0]).toEqual({
      id: "m_kr",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4.1",
      base_url: "https://api.openai.com/v1/chat/completions"
    });
    expect("api_key" in (saveSpy.mock.calls[0]?.[0] ?? {})).toBe(false);

    // Replace Key -> sends new api_key.
    fireEvent.click(within(sidebar).getByTestId("replace-key-m_kr"));
    fireEvent.change(within(sidebar).getByTestId("model-apikey-input"), {
      target: { value: "sk-rotated-999" }
    });
    fireEvent.click(within(sidebar).getByTestId("model-form-submit"));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(2));
    expect(saveSpy.mock.calls[1]?.[0]).toMatchObject({
      id: "m_kr",
      api_key: "sk-rotated-999"
    });

    // Delete Key -> sends clear_api_key: true and updates card state.
    fireEvent.click(within(sidebar).getByTestId("delete-key-m_kr"));
    await waitFor(() => expect(saveSpy).toHaveBeenCalledTimes(3));
    expect(saveSpy.mock.calls[2]?.[0]).toMatchObject({
      id: "m_kr",
      clear_api_key: true
    });
    expect(storageSpy.setItem).not.toHaveBeenCalled();
  });

  it("edits edge properties, reverses endpoints, blocks APP_DUPLICATE_EDGE, resets waypoints, and deletes edge via Outline + EdgePropertiesForm (WL-3)", async () => {
    const client = createStubClient(true);
    const edgeDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      document_revision: 5,
      pages: [
        {
          ...MOCK_DOC.pages[0],
          topology: {
            ...MOCK_DOC.pages[0].topology,
            nodes: [
              ...MOCK_DOC.pages[0].topology.nodes,
              { id: "ecs", kind: "aws_service", label: "ECS Service", parent: "vpc_1" }
            ],
            edges: [
              { id: "e_alb_ecs", from: "alb", to: "ecs", label: "HTTP", direction: "one_way", relation: "traffic" },
              { id: "e_ecs_alb", from: "ecs", to: "alb", label: "Return", direction: "one_way", relation: "traffic" },
              { id: "e_alb_ecs_auth", from: "alb", to: "ecs", label: "Auth", direction: "one_way", relation: "auth" }
            ]
          }
        }
      ]
    };
    const edgeLayout: LayoutResult = {
      ...MOCK_LAYOUT,
      nodes: {
        ...MOCK_LAYOUT.nodes,
        ecs: { body_rect: { x: 260, y: 90, w: 64, h: 64 }, label_rect: { x: 250, y: 160, w: 84, h: 18 }, label_lines: ["ECS Service"] }
      },
      edges: {
        e_alb_ecs: { points: [{ x: 164, y: 122 }, { x: 260, y: 122 }] },
        e_ecs_alb: { points: [{ x: 260, y: 132 }, { x: 164, y: 132 }] },
        e_alb_ecs_auth: { points: [{ x: 164, y: 142 }, { x: 260, y: 142 }] }
      }
    };
    vi.spyOn(client, "getLayout").mockResolvedValue({
      api_version: "1",
      document_revision: 5,
      topology_fingerprint: "sha256:topo-5",
      full_fingerprint: "sha256:full-5",
      document: edgeDoc,
      validation: { issues: [] },
      layouts: [edgeLayout]
    });
    const topoSpy = vi
      .spyOn(client, "applyTopologyPatch")
      .mockRejectedValueOnce(
        new ApiClientError(409, "APP_DUPLICATE_EDGE", "Duplicate edge e_ecs_alb")
      )
      .mockResolvedValue({
        document: edgeDoc,
        topology_fingerprint: "sha256:topo-6",
        full_fingerprint: "sha256:full-6",
        summary: { id: "aws_sample", title: "AWS Sample Architecture", document_revision: 6, topology_fingerprint: "sha256:topo-6", full_fingerprint: "sha256:full-6" },
        version: { version_id: "v6", document_revision: 6, actor: "web-user", summary: "Edge edit", created_at_epoch_secs: 1700000500 },
        validation: { issues: [] },
        layouts: [edgeLayout]
      });
    const layoutSpy = vi.spyOn(client, "applyLayoutPatch").mockResolvedValue({
      document: edgeDoc,
      topology_fingerprint: "sha256:topo-6",
      full_fingerprint: "sha256:full-7",
      summary: { id: "aws_sample", title: "AWS Sample Architecture", document_revision: 7, topology_fingerprint: "sha256:topo-6", full_fingerprint: "sha256:full-7" },
      version: { version_id: "v7", document_revision: 7, actor: "web-user", summary: "Reset waypoints", created_at_epoch_secs: 1700000501 },
      layouts: [edgeLayout]
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Select edge from Panels -> OutlinePanel -> lazy EdgePropertiesForm opens.
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(screen.getByTestId("panel-menu-outline"));
    fireEvent.click(await screen.findByTestId("outline-edge-e_alb_ecs"));

    const inspector = await screen.findByLabelText("Properties Inspector Drawer");
    expect(await within(inspector).findByTestId("edge-reverse-conflict-warning")).toBeTruthy();

    // Reverse button sends TopologyPatch to authoritative Rust engine which returns 409 APP_DUPLICATE_EDGE.
    fireEvent.click(within(inspector).getByTestId("edge-reverse-btn"));
    await waitFor(() => expect(screen.getByText(/APP_DUPLICATE_EDGE/)).toBeTruthy());
    expect(topoSpy).toHaveBeenCalledTimes(1);

    // Edit label, direction, relation, dashed, animated.
    fireEvent.change(within(inspector).getByTestId("edge-direction-select"), { target: { value: "bidirectional" } });
    fireEvent.change(within(inspector).getByTestId("edge-relation-select"), { target: { value: "event_trigger" } });
    fireEvent.click(within(inspector).getByTestId("edge-dashed-checkbox"));
    fireEvent.click(within(inspector).getByTestId("edge-animated-checkbox"));
    fireEvent.change(within(inspector).getByTestId("edge-label-input"), { target: { value: "SQS Event" } });
    fireEvent.submit(within(inspector).getByTestId("edge-label-input").closest("form")!);

    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(6));
    expect(topoSpy.mock.calls[1]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs", changes: { direction: "bidirectional" } });
    expect(topoSpy.mock.calls[2]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs", changes: { relation: "event_trigger" } });
    expect(topoSpy.mock.calls[3]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs", changes: { style: { dashed: true, animated: false } } });
    expect(topoSpy.mock.calls[4]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs", changes: { style: { dashed: true, animated: true } } });
    expect(topoSpy.mock.calls[5]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs", changes: { label: "SQS Event" } });

    // Reset Waypoints -> pure LayoutPatch set_edge_route with waypoints: [].
    fireEvent.click(within(inspector).getByTestId("edge-reset-waypoints-btn"));
    await waitFor(() => expect(layoutSpy).toHaveBeenCalledTimes(1));
    expect(layoutSpy.mock.calls[0]?.[1].patch.operations[0]).toMatchObject({ op: "set_edge_route", id: "e_alb_ecs", waypoints: [] });

    // Reverse non-conflicting parallel edge (distinct relation "auth") -> swaps from/to atomically.
    fireEvent.click(screen.getByTestId("outline-edge-e_alb_ecs_auth"));
    const authInspector = await screen.findByLabelText("Properties Inspector Drawer");
    expect(within(authInspector).queryByTestId("edge-reverse-conflict-warning")).toBeNull();
    fireEvent.click(within(authInspector).getByTestId("edge-reverse-btn"));
    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(7));
    expect(topoSpy.mock.calls[6]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs_auth", changes: { from: "ecs", to: "alb" } });

    // Delete Edge -> delete_edge TopologyPatch.
    fireEvent.click(within(authInspector).getByTestId("edge-delete-btn"));
    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(8));
    expect(topoSpy.mock.calls[7]?.[1].patch.operations[0]).toEqual({ op: "delete_edge", id: "e_alb_ecs_auth" });
  });

  it("supports read-only Ask mode with safe Markdown rendering, disables Ask without active doc, and never mutates document revision (WL-4)", async () => {
    // 1. No active document -> Ask & Patch tabs disabled.
    const emptyClient = createStubClient(false);
    const { unmount } = render(<App client={emptyClient} />);
    fireEvent.click(await screen.findByTestId("dock-ai"));
    const emptyDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect((within(emptyDrawer).getByRole("button", { name: /^Ask$/i }) as HTMLButtonElement).disabled).toBe(true);
    expect((within(emptyDrawer).getByRole("button", { name: /^Patch$/i }) as HTMLButtonElement).disabled).toBe(true);
    unmount();

    // 2. Active document -> Ask submits question, renders safe Markdown, never calls patch/commit or changes revision.
    const client = createStubClient(true);
    const askSpy = vi.spyOn(client, "askAiQuestion").mockResolvedValue({
      api_version: "1",
      request_id: "ask-req-1",
      provider_id: "mock",
      model_id: "mock-architect",
      answer_markdown:
        "# Traffic Flow\n- Use **Multi-AZ** `RDS`\n- Untrusted <script>alert(1)</script>\n```hcl\nresource \"aws_lb\" \"main\" {}\n```"
    });
    const proposeSpy = vi.spyOn(client, "proposeAiEdit");
    const generateSpy = vi.spyOn(client, "generateAiArchitecture");
    const commitSpy = vi.spyOn(client, "commitAiProposal");
    const topoSpy = vi.spyOn(client, "applyTopologyPatch");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    fireEvent.click(within(aiDrawer).getByRole("button", { name: /^Ask$/i }));

    fireEvent.change(within(aiDrawer).getByLabelText("AI Prompt"), {
      target: { value: "Explain SPOFs in this diagram" }
    });
    fireEvent.click(within(aiDrawer).getByRole("button", { name: /Ask AI Question/i }));

    await waitFor(() => expect(askSpy).toHaveBeenCalledTimes(1));
    expect(askSpy.mock.calls[0]?.[0]).toBe("aws_sample");
    expect(askSpy.mock.calls[0]?.[1]).toBe("Explain SPOFs in this diagram");

    const markdown = await within(aiDrawer).findByTestId("safe-markdown");
    expect(markdown.textContent).toContain("Traffic Flow");
    expect(markdown.querySelector("strong")?.textContent).toBe("Multi-AZ");
    expect(markdown.querySelector("code")?.textContent).toBe("RDS");
    expect(markdown.querySelector("script")).toBeNull();
    expect(markdown.textContent).toContain("<script>alert(1)</script>");

    // Never produces proposal, never commits, and leaves document revision untouched at r1.
    expect(within(aiDrawer).queryByTestId("ai-approve-commit-btn")).toBeNull();
    expect(proposeSpy).not.toHaveBeenCalled();
    expect(generateSpy).not.toHaveBeenCalled();
    expect(commitSpy).not.toHaveBeenCalled();
    expect(topoSpy).not.toHaveBeenCalled();
    expect(screen.getByText(/AWS Sample Architecture \(r1\)/)).toBeTruthy();
  });

  it("displays SSE retrying_provider progress telemetry from 1/5 to 5/5 (WL-4)", async () => {
    const client = createStubClient(true);
    let sseListener: ((env: SseEnvelope) => void) | null = null;
    vi.spyOn(client, "subscribeEvents").mockImplementation((cb) => {
      sseListener = cb;
      return () => {
        sseListener = null;
      };
    });
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockImplementation(() => new Promise(() => {}));

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Retry progress test" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));
    const reqId = proposeSpy.mock.calls[0]?.[4]?.requestId;

    for (const attempt of [1, 2, 5]) {
      act(() => {
        sseListener?.({
          schema_version: 1,
          event: "ai_progress",
          data: {
            schema_version: 1,
            request_id: reqId,
            provider: "openai",
            stage: "retrying_provider",
            round: 1,
            max_rounds: 3,
            message: "",
            retry: {
              attempt,
              max_attempts: 5,
              status_code: 503,
              delay_ms: 2000,
              retryable: true
            }
          }
        });
      });
    }

    const feed = await screen.findByTestId("ai-progress-feed");
    expect(feed.textContent).toContain("Transient error (HTTP 503), waiting to retry 1/5 (2s)...");
    expect(feed.textContent).toContain("Transient error (HTTP 503), waiting to retry 5/5 (2s)...");
  });

  it("opens lazy QuickSearchModal on Ctrl+K, filters elements, shows empty state, and selects on Enter (WL-5A)", async () => {
    const client = createStubClient(true);
    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const modal = await screen.findByTestId("quick-search-modal");
    const input = within(modal).getByTestId("quick-search-input");

    fireEvent.change(input, { target: { value: "nonexistent-xyz" } });
    expect(within(modal).getByTestId("quick-search-empty")).toBeTruthy();

    fireEvent.change(input, { target: { value: "Application LB" } });
    expect(within(modal).getByTestId("quick-search-item-alb")).toBeTruthy();
    fireEvent.keyDown(input, { key: "Enter" });

    await waitFor(() => expect(screen.queryByTestId("quick-search-modal")).toBeNull());
    const inspector = await screen.findByLabelText("Properties Inspector Drawer");
    expect(within(inspector).getByDisplayValue("Application LB")).toBeTruthy();
  });

  it("supports interactive Pricing What-If mode, unknown_sku_node_ids, quantity bounds, and explicit Save SKU/Qty CAS (WL-5B)", async () => {
    const client = createStubClient(true);
    vi.spyOn(client, "getPricingReport").mockResolvedValue({
      engine_version: "1",
      price_source: "offline-snapshot",
      effective_date: "2026-01-01",
      ttl_days: 30,
      confidence: "high",
      currency: "USD",
      region: "us-east-1",
      document_id: "aws_sample",
      document_revision: 1,
      page_id: "page_main",
      topology_fingerprint: "sha256:topo-1",
      line_items: [
        {
          node_id: "alb",
          label: "Application LB",
          service_key: "elbv2",
          sku: "alb.standard",
          quantity: 1,
          monthly_usd_min: 18,
          monthly_usd_est: 22.5,
          monthly_usd_max: 30,
          assumption: "1 ALB"
        }
      ],
      totals_by_container: {},
      total_monthly_usd_min: 18,
      total_monthly_usd_est: 22.5,
      total_monthly_usd_max: 30,
      unpriced_node_ids: [],
      unknown_sku_node_ids: []
    });
    const whatIfSpy = vi.spyOn(client, "estimatePricingWhatIf").mockResolvedValue({
      engine_version: "1",
      price_source: "offline-snapshot",
      effective_date: "2026-01-01",
      ttl_days: 30,
      confidence: "high",
      currency: "USD",
      region: "us-east-1",
      document_id: "aws_sample",
      document_revision: 1,
      page_id: "page_main",
      topology_fingerprint: "sha256:topo-1",
      line_items: [
        {
          node_id: "alb",
          label: "Application LB",
          service_key: "elbv2",
          sku: "bad.sku",
          quantity: 3,
          unknown_sku: true,
          monthly_usd_min: 0,
          monthly_usd_est: 0,
          monthly_usd_max: 0,
          assumption: "Unknown SKU"
        }
      ],
      totals_by_container: {},
      total_monthly_usd_min: 0,
      total_monthly_usd_est: 0,
      total_monthly_usd_max: 0,
      unpriced_node_ids: [],
      unknown_sku_node_ids: ["alb"]
    });
    const patchSpy = vi.spyOn(client, "applyTopologyPatch").mockResolvedValue({
      document: MOCK_DOC,
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: { id: "aws_sample", title: "AWS Sample Architecture", document_revision: 2, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-2" },
      version: { version_id: "v2", document_revision: 2, actor: "web-user", summary: "Pricing", created_at_epoch_secs: 1700000001 },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Pricing/i }));

    const skuInput = await screen.findByTestId("pricing-sku-alb");
    const qtyInput = screen.getByTestId("pricing-qty-alb");
    fireEvent.change(skuInput, { target: { value: "bad.sku" } });
    fireEvent.change(qtyInput, { target: { value: "-5" } });
    expect(screen.getByTestId("pricing-whatif-badge")).toBeTruthy();

    fireEvent.click(screen.getByTestId("pricing-recalc-btn"));
    expect(await screen.findByText(/PRICING_INVALID_QUANTITY/)).toBeTruthy();
    expect(whatIfSpy).not.toHaveBeenCalled();

    fireEvent.change(qtyInput, { target: { value: "3" } });
    fireEvent.click(screen.getByTestId("pricing-recalc-btn"));
    await waitFor(() => expect(whatIfSpy).toHaveBeenCalledWith("aws_sample", {
      region: "us-east-1",
      page_id: "page_main",
      workload_preset: "production",
      overrides: { alb: { sku: "bad.sku", quantity: 3 } }
    }));
    expect(await screen.findByTestId("pricing-unknown-badge-alb")).toBeTruthy();
    expect(screen.getByTestId("pricing-unknown-skus").textContent).toContain("alb");
    expect(patchSpy).not.toHaveBeenCalled();

    // Explicit Save SKU/Qty persists via UpdateNode CAS.
    fireEvent.click(screen.getByTestId("pricing-save-alb"));
    await waitFor(() => expect(patchSpy).toHaveBeenCalledTimes(1));
    expect(patchSpy.mock.calls[0]?.[1].patch.operations[0]).toEqual({
      op: "update_node",
      id: "alb",
      changes: { pricing: { region: "us-east-1", sku: "bad.sku", quantity: 3 } }
    });
  });

  it("loads workspace IaC files, rejects oversized upload, compares path, and applies approval-gated drift sync (WL-5C)", async () => {
    const client = createStubClient(true);
    vi.spyOn(client, "listWorkspaceIacFiles").mockResolvedValue([
      { rel_path: "terraform/main.tf", size_bytes: 256, extension: "tf" }
    ]);
    const comparePathSpy = vi.spyOn(client, "compareDriftPath").mockResolvedValue({
      proposal_id: "p_drift_top",
      document_id: "aws_sample",
      document_revision: 1,
      requires_approval: true,
      approval_token: { proposal_id: "p_drift_top", hmac: "hmac_tok_1" },
      base_topology_fingerprint: "sha256:topo-1",
      comparison: {
        import_preview: { source_kind: "terraform", source_id: "terraform/main.tf", mapped_count: 1, unknown_resources: [], requires_approval: true, warnings: [] },
        drift: {
          report_id: "dr_1",
          policy: "manual_approval_merge",
          diagram_id: "aws_sample",
          diagram_revision: 1,
          diagram_topology_fingerprint: "sha256:topo-1",
          source_kind: "terraform",
          source_id: "terraform/main.tf",
          source_fingerprint: "sha256:src-1",
          items: [],
          stale_candidates: [],
          in_sync_count: 1,
          requires_approval: true
        },
        source_to_diagram_proposal: {
          proposal_id: "p_iac_1",
          document_id: "aws_sample",
          document_revision: 1,
          requires_approval: true,
          layout_pins_preserved: true,
          stale_candidates_preserved: [],
          topology_patch: { summary: "Add S3", operations: [] }
        },
        diagram_to_iac_proposal: {
          proposal_id: "p_diag_1",
          document_id: "aws_sample",
          document_revision: 1,
          requires_approval: true,
          presentation_only_skipped: true,
          operations: [],
          proposed_hcl_preview: ""
        }
      }
    });
    const syncSpy = vi.spyOn(client, "applyDriftSync").mockResolvedValue({
      api_version: "1",
      outcome: { direction: "iac_to_diagram", written_files: [] }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(screen.getByRole("menuitem", { name: /^Drift/i }));

    const select = await screen.findByTestId("drift-workspace-select");
    expect(select.textContent).toContain("terraform/main.tf");

    // Reject oversized (> 512 KiB) upload cleanly.
    const bigFile = new File([new Uint8Array(513 * 1024)], "huge.tf", { type: "text/plain" });
    fireEvent.change(screen.getByTestId("drift-file-upload"), { target: { files: [bigFile] } });
    expect(await screen.findByText(/exceeds 512 KiB/i)).toBeTruthy();

    // Compare workspace file and approve sync.
    fireEvent.click(screen.getByTestId("drift-compare-path-btn"));
    await waitFor(() => expect(comparePathSpy).toHaveBeenCalledWith("aws_sample", {
      rel_path: "terraform/main.tf",
      source_kind: "terraform",
      policy: "manual_approval_merge"
    }));

    fireEvent.click(screen.getByRole("button", { name: /IaC -> Diagram Proposal/i }));
    fireEvent.click(await screen.findByTestId("drift-apply-sync-btn"));
    await waitFor(() => expect(syncSpy).toHaveBeenCalledTimes(1));
    expect(syncSpy.mock.calls[0]?.[1]).toMatchObject({
      direction: "iac_to_diagram",
      proposal_id: "p_drift_top",
      expected_document_revision: 1,
      base_topology_fingerprint: "sha256:topo-1",
      approval_token: { proposal_id: "p_drift_top", hmac: "hmac_tok_1" }
    });
  });

  it("validates long-spec uploads/limits, forwards specMode/maxPages with bounded chat excerpt, and supports Stop in SpecEditorModal (B7-3)", async () => {
    const client = createStubClient(true);
    let capturedSignal: AbortSignal | undefined;
    let resolvePending: ((v: never) => void) | undefined;
    const genSpy = vi.spyOn(client, "generateAiArchitecture").mockImplementation((_prompt, opts) => {
      capturedSignal = opts?.signal;
      return new Promise((resolve) => {
        resolvePending = resolve as (v: never) => void;
      });
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByRole("button", { name: /^Generate New$/i }));
    fireEvent.click(screen.getByTestId("open-spec-editor-btn"));

    const modal = await screen.findByTestId("spec-editor-modal");
    expect(within(modal).getByTestId("spec-counters").textContent).toContain("/200000 chars");

    // Reject unsupported extension
    const fileInput = within(modal).getByTestId("spec-file-input") as HTMLInputElement;
    fireEvent.change(fileInput, { target: { files: [new File(["bin"], "bad.exe")] } });
    expect(within(modal).getByTestId("spec-admission-error").textContent).toContain("Use .md or .txt.");

    // Reject oversized text > 200,000 Unicode chars
    fireEvent.change(within(modal).getByTestId("spec-textarea"), { target: { value: "x".repeat(200_001) } });
    expect(within(modal).getByTestId("spec-admission-error").textContent).toContain("Exceeds 200K chars");
    expect((within(modal).getByTestId("spec-submit-btn") as HTMLButtonElement).disabled).toBe(true);

    // Valid long-spec input
    const longSpec = `# Edge\n## Compute\n${"Service requirement details. ".repeat(100)}`;
    fireEvent.change(within(modal).getByTestId("spec-textarea"), { target: { value: longSpec } });
    expect(within(modal).getByTestId("spec-long-badge")).toBeTruthy();
    fireEvent.change(within(modal).getByTestId("spec-mode-select"), { target: { value: "multi_page" } });
    fireEvent.change(within(modal).getByTestId("spec-max-pages-select"), { target: { value: "3" } });
    fireEvent.click(within(modal).getByTestId("spec-submit-btn"));

    await waitFor(() =>
      expect(genSpy).toHaveBeenCalledWith(
        longSpec,
        expect.objectContaining({ specMode: "multi_page", maxPages: 3, signal: expect.any(AbortSignal) })
      )
    );

    const historyText = screen.getByTestId("ai-chat-history").textContent ?? "";
    expect(historyText.length).toBeLessThan(400);
    expect(historyText).toContain(`(${longSpec.length} chars)`);

    // Re-open SpecEditorModal while in-flight and click Stop to abort
    fireEvent.click(screen.getByTestId("open-spec-editor-btn"));
    const modalWhileBusy = await screen.findByTestId("spec-editor-modal");
    fireEvent.click(within(modalWhileBusy).getByTestId("spec-cancel-btn"));
    expect(capturedSignal?.aborted).toBe(true);
    resolvePending?.(undefined as never);
  });

  it("renders SpecCoverageSummary, warning banners, unknown services, and switches multi-page preview layouts (B7-3)", async () => {
    const client = createStubClient(true);
    const page1Layout: LayoutResult = {
      page_id: "page_1",
      bounds: { x: 0, y: 0, w: 500, h: 350 },
      topology_fingerprint: "fp-p1",
      full_fingerprint: "ffp-p1",
      containers: {},
      nodes: {
        cf_edge: { body_rect: { x: 80, y: 80, w: 120, h: 76 }, label_rect: { x: 80, y: 160, w: 120, h: 20 }, label_lines: ["CloudFront Edge"] }
      },
      edges: {}
    };
    const page2Layout: LayoutResult = {
      page_id: "page_2",
      bounds: { x: 0, y: 0, w: 500, h: 350 },
      topology_fingerprint: "fp-p2",
      full_fingerprint: "ffp-p2",
      containers: {},
      nodes: {
        rds_main: { body_rect: { x: 100, y: 100, w: 120, h: 76 }, label_rect: { x: 100, y: 180, w: 120, h: 20 }, label_lines: ["Orders Aurora"] }
      },
      edges: {}
    };

    vi.spyOn(client, "generateAiArchitecture").mockResolvedValue({
      proposal_id: "prop_b7_multi",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      proposed_document: {
        schema_version: 2,
        document_revision: 1,
        meta: { id: "aws_sample", title: "Multi-Page PRD" },
        pages: [
          {
            id: "page_1",
            name: "Edge & Ingress",
            topology: { containers: [], nodes: [{ id: "cf_edge", kind: "aws_service", label: "CloudFront Edge", catalog_ref: { slug: "cloudfront" } }], edges: [] }
          },
          {
            id: "page_2",
            name: "Data & Storage",
            topology: { containers: [], nodes: [{ id: "rds_main", kind: "aws_service", label: "Orders Aurora", catalog_ref: { slug: "rds" } }], edges: [] }
          }
        ]
      },
      preview_layout: page1Layout,
      page_layouts: [page1Layout, page2Layout],
      blueprint: {
        project_summary: "Multi-Page PRD",
        requirements: [
          { id: "REQ-1", title: "Edge CDN", priority: "hard", section_hint: 1, expected_services: ["cloudfront"], target_page_id: "page_1" },
          { id: "REQ-2", title: "Ledger", priority: "hard", section_hint: 2, expected_services: ["quantum_ledger"], target_page_id: "page_2" }
        ],
        pages: [
          { page_id: "page_1", page_name: "Edge & Ingress", tier_focus: "Ingress" },
          { page_id: "page_2", page_name: "Data & Storage", tier_focus: "Storage" }
        ],
        unknown_services: ["quantum_ledger"],
        assumptions: []
      },
      coverage_report: {
        policy_version: "1",
        total_requirements: 2,
        exact_count: 1,
        partial_count: 0,
        missing_count: 0,
        ambiguous_count: 0,
        unsupported_count: 1,
        coverage_pct: 50,
        threshold_pct: 85,
        passes_threshold: false,
        hard_requirements_satisfied: false,
        items: [
          { requirement_id: "REQ-1", title: "Edge CDN", priority: "hard", status: "exact", covered_by_node_ids: ["cf_edge"], covered_by_edge_ids: [], missing_services: [], source_section_indices: [1], confidence: 1, evidence_summary: "CloudFront present", requires_human_review: false },
          { requirement_id: "REQ-2", title: "Ledger", priority: "hard", status: "unsupported", covered_by_node_ids: [], covered_by_edge_ids: [], missing_services: ["quantum_ledger"], source_section_indices: [2], confidence: 0, evidence_summary: "No native service", requires_human_review: true }
        ],
        source_digest: "sha256:src",
        catalog_content_hash: "sha256:cat",
        ruleset_hash: "sha256:rules"
      },
      provenance: { document_id: "aws_sample", base_document_revision: 1, base_topology_fingerprint: "sha256:topo-1", provider_id: "mock", model_id: "mock-v1" }
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.click(await screen.findByRole("button", { name: /^Generate New$/i }));
    fireEvent.change(screen.getByLabelText("AI Prompt"), { target: { value: "Build multi-page edge + data" } });
    fireEvent.click(screen.getByRole("button", { name: /Generate Preview/i }));

    const summary = await screen.findByTestId("spec-coverage-summary");
    expect(summary.textContent).toContain("Spec Coverage: 50% (1/2)");
    expect(within(summary).getByTestId("coverage-review-warning")).toBeTruthy();
    expect(within(summary).getByTestId("coverage-unknown-services").textContent).toContain("quantum_ledger");

    // Canvas initially shows Page 1 node
    expect(await screen.findByText("CloudFront Edge")).toBeTruthy();

    // Switch preview page to Page 2
    fireEvent.click(within(summary).getByTestId("preview-page-btn-page_2"));
    expect(await screen.findByText("Orders Aurora")).toBeTruthy();
  });

  it("duplicates a user canvas from My Canvases dropdown and shows toast notification (WLP-2)", async () => {
    const client = createStubClient(true);
    const copyDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      document_revision: 1,
      meta: { id: "aws_sample_copy", title: "AWS Sample Architecture (My Copy)" }
    };
    const saveCopySpy = vi.spyOn(client, "saveCopy").mockResolvedValue({
      document: copyDoc,
      topology_fingerprint: "sha256:topo-1",
      full_fingerprint: "sha256:full-1",
      summary: {
        id: "aws_sample_copy",
        title: "AWS Sample Architecture (My Copy)",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1"
      },
      version: {
        version_id: "ver_copy",
        document_revision: 1,
        actor: "web-user",
        summary: "Saved persistent copy",
        created_at_epoch_secs: 1700000500
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByRole("button", { name: /Active architecture document/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Duplicate AWS Sample Architecture" }));

    await waitFor(() => expect(saveCopySpy).toHaveBeenCalledWith("aws_sample", undefined));
    const toasts = await screen.findAllByTestId("toast-item");
    expect(toasts.some((el) => el.textContent?.includes("AWS Sample Architecture (My Copy)"))).toBe(true);
  });

  it("deletes active canvas via inline confirmation (no window.confirm), switches to next user canvas, and clears to empty state when last deleted (WLP-2)", async () => {
    const confirmSpy = vi.spyOn(window, "confirm").mockImplementation(() => {
      throw new Error("window.confirm must never be called");
    });

    const docTwo: ArchitectureDocument = {
      ...MOCK_DOC,
      document_revision: 2,
      meta: { id: "doc_second", title: "Second Architecture" }
    };
    const client = createStubClient(false);
    let currentDocs = [
      {
        id: "aws_sample",
        title: "AWS Sample Architecture",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-1",
        full_fingerprint: "sha256:full-1"
      },
      {
        id: "doc_second",
        title: "Second Architecture",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-2",
        full_fingerprint: "sha256:full-2"
      }
    ];
    vi.spyOn(client, "listDocuments").mockImplementation(async () => currentDocs);
    vi.spyOn(client, "getLayout").mockImplementation(async (docId) => ({
      api_version: "1",
      document_revision: docId === "doc_second" ? 2 : 1,
      topology_fingerprint: docId === "doc_second" ? "sha256:topo-2" : "sha256:topo-1",
      full_fingerprint: docId === "doc_second" ? "sha256:full-2" : "sha256:full-1",
      document: docId === "doc_second" ? docTwo : MOCK_DOC,
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    }));

    const approvalSpy = vi.spyOn(client, "requestDeleteApproval").mockImplementation(async (docId, rev) => ({
      api_version: "v1",
      proposal_id: `delete_doc:${docId}:r${rev}`,
      approval_token: {
        token_id: `tok_${docId}`,
        proposal_id: `delete_doc:${docId}:r${rev}`,
        action: "delete_document",
        actor: { kind: "web_user" },
        document_id: docId,
        expected_revision: rev,
        topology_fingerprint: "sha256:topo-1",
        expires_at_epoch_secs: 1700009999,
        nonce: `nonce_${docId}`,
        signature: "sig"
      },
      topology_fingerprint: "sha256:topo-1",
      expires_at_epoch_secs: 1700009999
    }));
    const deleteSpy = vi.spyOn(client, "deleteDocument").mockImplementation(async (docId, rev) => {
      const removed = currentDocs.find((d) => d.id === docId)!;
      currentDocs = currentDocs.filter((d) => d.id !== docId);
      return {
        api_version: "v1",
        deleted: { ...removed, document_revision: rev }
      };
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    // Open My Canvases, click Delete on active doc -> Cancel does NOT delete.
    fireEvent.click(screen.getByRole("button", { name: /Active architecture document/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete AWS Sample Architecture" }));
    expect(screen.getByRole("button", { name: "Confirm Delete" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(approvalSpy).not.toHaveBeenCalled();
    expect(deleteSpy).not.toHaveBeenCalled();

    // Click Delete again -> Confirm Delete calls delete-approval then DELETE, switches to Second Architecture.
    fireEvent.click(screen.getByRole("button", { name: "Delete AWS Sample Architecture" }));
    fireEvent.click(screen.getByRole("button", { name: "Confirm Delete" }));

    await waitFor(() => expect(approvalSpy).toHaveBeenCalledWith("aws_sample", 1));
    await waitFor(() =>
      expect(deleteSpy).toHaveBeenCalledWith(
        "aws_sample",
        1,
        expect.objectContaining({ proposal_id: "delete_doc:aws_sample:r1" })
      )
    );
    expect(await screen.findByText(/Second Architecture \(r2\)/i)).toBeTruthy();
    const firstToastSet = await screen.findAllByTestId("toast-item");
    expect(firstToastSet.some((el) => el.textContent?.includes('Deleted canvas "AWS Sample Architecture"'))).toBe(
      true
    );

    // Delete the final remaining user doc -> switches cleanly to Welcome Empty State.
    fireEvent.click(screen.getByRole("button", { name: /Active architecture document/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Second Architecture" }));
    fireEvent.click(screen.getByRole("button", { name: "Confirm Delete" }));

    await waitFor(() => expect(approvalSpy).toHaveBeenCalledWith("doc_second", 2));
    expect(await screen.findByTestId("welcome-empty-state")).toBeTruthy();
    expect(confirmSpy).not.toHaveBeenCalled();
  });

  it("renders MCP Approval Inbox pending/expired proposals, previews on canvas, commits via 2-step approval, and rejects (WLP-3)", async () => {
    const client = createStubClient(true);
    let proposals: McpProposalSummaryDto[] = [
      {
        schema_version: 1,
        proposal_id: "prop_mcp_1",
        document_id: "aws_sample",
        base_revision: 1,
        fingerprint: "sha256:topo-1",
        status: "pending_approval",
        created_at_epoch_secs: 1700000000,
        expires_at_epoch_secs: Math.floor(Date.now() / 1000) + 900,
        actor: { mcp_agent: { client: "claude-desktop" } },
        diff: {
          patch_summary: "Add WAF in front of ALB",
          added: 1,
          updated: 1,
          deleted: 0,
          added_nodes: ["waf"],
          updated_nodes: ["alb"]
        }
      },
      {
        schema_version: 1,
        proposal_id: "prop_mcp_exp",
        document_id: "aws_sample",
        base_revision: 1,
        fingerprint: "sha256:topo-1",
        status: "expired",
        created_at_epoch_secs: 1700000000,
        expires_at_epoch_secs: 1700000100,
        actor: "mcp-agent:cursor",
        diff: { patch_summary: "Old expired patch", added: 0, updated: 1, deleted: 0 }
      }
    ];
    vi.spyOn(client, "listMcpProposals").mockImplementation(async () => ({
      api_version: "1",
      schema_version: 1,
      proposals
    }));

    const previewDoc: ArchitectureDocument = {
      ...MOCK_DOC,
      pages: [
        {
          ...MOCK_DOC.pages[0],
          topology: {
            ...MOCK_DOC.pages[0].topology,
            nodes: [
              ...MOCK_DOC.pages[0].topology.nodes,
              { id: "waf", kind: "aws_service", label: "AWS WAF", catalog_ref: { slug: "waf" } }
            ]
          }
        }
      ]
    };
    const previewLayout: LayoutResult = {
      ...MOCK_LAYOUT,
      nodes: {
        ...MOCK_LAYOUT.nodes,
        waf: { body_rect: { x: 20, y: 90, w: 72, h: 64 }, label_rect: { x: 20, y: 158, w: 72, h: 20 }, label_lines: ["AWS WAF"] }
      }
    };
    const previewSpy = vi.spyOn(client, "previewMcpProposal").mockResolvedValue({
      api_version: "1",
      schema_version: 1,
      proposal_id: "prop_mcp_1",
      document_id: "aws_sample",
      base_revision: 1,
      fingerprint: "sha256:topo-1",
      status: "pending_approval",
      created_at_epoch_secs: 1700000000,
      expires_at_epoch_secs: Math.floor(Date.now() / 1000) + 900,
      diff: { patch_summary: "Add WAF in front of ALB", added_nodes: ["waf"], updated_nodes: ["alb"] },
      proposed_document: previewDoc,
      page_layouts: [previewLayout],
      validation: { issues: [] }
    });

    const decideSpy = vi.spyOn(client, "decideMcpProposal").mockImplementation(async (_docId, pid, payload) => {
      if (payload.decision === "mark_approved") {
        return { api_version: "1", proposal_id: pid, status: "approved_by_human", committed: false, approval_token_id: "tok_1" };
      }
      if (payload.decision === "approve") {
        proposals = proposals.filter((p) => p.proposal_id !== pid);
        return {
          api_version: "1",
          proposal_id: pid,
          status: "committed",
          committed: true,
          document: { ...previewDoc, document_revision: 2 },
          summary: { id: "aws_sample", title: "AWS Sample Architecture", document_revision: 2, topology_fingerprint: "sha256:topo-2", full_fingerprint: "sha256:full-2" }
        };
      }
      proposals = proposals.filter((p) => p.proposal_id !== pid);
      return { api_version: "1", proposal_id: pid, status: "rejected", committed: false };
    });

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    const inboxBtn = await screen.findByTestId("mcp-inbox-button");
    await waitFor(() => expect(inboxBtn.getAttribute("aria-label")).toContain("1 pending"));
    fireEvent.click(inboxBtn);

    const modal = await screen.findByTestId("mcp-inbox-modal");
    const expRow = within(modal).getByTestId("mcp-proposal-row-prop_mcp_exp");
    expect((within(expRow).getByRole("button", { name: /Approve & Commit/i }) as HTMLButtonElement).disabled).toBe(true);
    expect(expRow.textContent).toContain("Proposal expired");

    const pendingRow = within(modal).getByTestId("mcp-proposal-row-prop_mcp_1");
    expect(pendingRow.textContent).toContain("mcp-agent:claude-desktop");
    expect(pendingRow.textContent).toContain("+1 added");
    expect(pendingRow.textContent).toContain("~1 updated");

    // Preview on Canvas -> closes modal, shows preview banner & proposed node.
    fireEvent.click(within(pendingRow).getByRole("button", { name: /Preview on Canvas/i }));
    await waitFor(() => expect(previewSpy).toHaveBeenCalledWith("aws_sample", "prop_mcp_1"));
    expect(screen.queryByTestId("mcp-inbox-modal")).toBeNull();
    const banner = await screen.findByTestId("canvas-preview-banner");
    expect(banner.textContent).toContain("Add WAF in front of ALB");

    // Approve & Commit from preview banner -> 2-step mark_approved -> approve.
    fireEvent.click(within(banner).getByRole("button", { name: /Approve & Commit/i }));
    await waitFor(() => expect(decideSpy).toHaveBeenCalledTimes(2));
    expect(decideSpy).toHaveBeenNthCalledWith(1, "aws_sample", "prop_mcp_1", {
      decision: "mark_approved",
      expected_document_revision: 1
    });
    expect(decideSpy).toHaveBeenNthCalledWith(2, "aws_sample", "prop_mcp_1", {
      decision: "approve",
      expected_document_revision: 1
    });

    // Add another pending proposal and test Reject inside modal.
    proposals = [
      {
        schema_version: 1,
        proposal_id: "prop_mcp_2",
        document_id: "aws_sample",
        base_revision: 2,
        fingerprint: "sha256:topo-2",
        status: "pending_approval",
        created_at_epoch_secs: 1700000010,
        expires_at_epoch_secs: Math.floor(Date.now() / 1000) + 900,
        actor: "mcp-agent:windsurf",
        diff: { patch_summary: "Delete ALB", deleted: 1, has_destructive_deletes: true }
      }
    ];
    fireEvent.click(screen.getByTestId("mcp-inbox-button"));
    const reopened = await screen.findByTestId("mcp-inbox-modal");
    fireEvent.click(within(reopened).getByRole("button", { name: /Refresh/i }));
    const rejectRow = await within(reopened).findByTestId("mcp-proposal-row-prop_mcp_2");
    fireEvent.click(within(rejectRow).getByRole("button", { name: /Reject/i }));
    await waitFor(() =>
      expect(decideSpy).toHaveBeenCalledWith("aws_sample", "prop_mcp_2", {
        decision: "reject",
        expected_document_revision: 1
      })
    );
  });

  it("handles external_doc_updated SSE event: ignores revision <= current, shows external-update-banner without auto-overwriting, and reloads on Reload Latest (WLP-3)", async () => {
    const client = createStubClient(true);
    let sseListener: ((env: SseEnvelope) => void) | null = null;
    vi.spyOn(client, "subscribeEvents").mockImplementation((cb) => {
      sseListener = cb;
      return () => {
        sseListener = null;
      };
    });
    const getLayoutSpy = vi.spyOn(client, "getLayout");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    const callsAfterMount = getLayoutSpy.mock.calls.length;

    // Same or lower revision -> ignored (no banner).
    act(() => {
      sseListener?.({ schema_version: 1, event: "external_doc_updated", data: { document_id: "aws_sample", revision: 1 } });
      sseListener?.({ schema_version: 1, event: "external_doc_updated", data: { document_id: "other_doc", revision: 9 } });
    });
    expect(screen.queryByTestId("external-update-banner")).toBeNull();

    // Higher revision for active doc -> shows banner, does NOT auto-overwrite canvas.
    act(() => {
      sseListener?.({ schema_version: 1, event: "external_doc_updated", data: { document_id: "aws_sample", revision: 3 } });
    });
    const extBanner = await screen.findByTestId("external-update-banner");
    expect(extBanner.textContent).toContain("Document changed externally (r1 -> r3) by MCP/CLI");
    expect(getLayoutSpy).toHaveBeenCalledTimes(callsAfterMount);

    // Click Reload Latest -> refreshes document and clears banner.
    fireEvent.click(within(extBanner).getByRole("button", { name: /Reload Latest/i }));
    await waitFor(() => expect(getLayoutSpy.mock.calls.length).toBeGreaterThan(callsAfterMount));
    await waitFor(() => expect(screen.queryByTestId("external-update-banner")).toBeNull());
  });

  it("never fetches /api/v1/catalog/icons SVGs for containers or nodes in metadata-only mode", async () => {
    const client = createStubClient(true);
    const metaOnlyDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "aws_sample", title: "Metadata-Only Icon Gate" },
      pages: [
        {
          id: "page_main",
          name: "Main",
          topology: {
            containers: [
              { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" },
              { id: "region_1", kind: "region", label: "us-east-1", parent: "aws_cloud" }
            ],
            nodes: [
              {
                id: "lambda_1",
                kind: "service",
                label: "Demo Lambda",
                parent: "region_1",
                catalog_ref: {
                  entry_id: "service:compute:aws-lambda",
                  slug: "aws-lambda",
                  asset: "icons/services/compute/aws-lambda.svg"
                }
              }
            ],
            edges: []
          }
        }
      ]
    };
    const metaOnlyLayout: LayoutResult = {
      page_id: "page_main",
      bounds: { x: 0, y: 0, w: 600, h: 320 },
      topology_fingerprint: "sha256:topo-meta",
      full_fingerprint: "sha256:full-meta",
      containers: {
        aws_cloud: {
          outer_rect: { x: 10, y: 10, w: 560, h: 280 },
          header_rect: { x: 10, y: 10, w: 560, h: 28 },
          content_rect: { x: 20, y: 42, w: 540, h: 238 }
        },
        region_1: {
          outer_rect: { x: 30, y: 50, w: 500, h: 220 },
          header_rect: { x: 30, y: 50, w: 500, h: 28 },
          content_rect: { x: 40, y: 82, w: 480, h: 178 }
        }
      },
      nodes: {
        lambda_1: {
          body_rect: { x: 80, y: 110, w: 64, h: 64 },
          label_rect: { x: 64, y: 180, w: 96, h: 20 },
          label_lines: ["Demo Lambda"]
        }
      },
      edges: {}
    };

    vi.spyOn(client, "getLayout").mockResolvedValue({
      api_version: "1",
      document_revision: 1,
      topology_fingerprint: "sha256:topo-meta",
      full_fingerprint: "sha256:full-meta",
      document: metaOnlyDoc,
      validation: { issues: [] },
      layouts: [metaOnlyLayout]
    });
    const fetchIconSpy = vi.spyOn(client, "fetchIconDataUrl").mockResolvedValue(null);

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    await screen.findByTestId("node-label-lambda_1");

    expect(fetchIconSpy).not.toHaveBeenCalled();
  });

  it("blocks blank visual preview, shows warning, and disables Approve & Commit on empty ready_for_approval proposal", async () => {
    const client = createStubClient(true);
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_empty_noop",
      document_id: "aws_sample",
      status: "ready_for_approval",
      rounds_used: 1,
      requires_approval: true,
      committed: false,
      proposed_document: {
        ...MOCK_DOC,
        pages: [{ id: "page_main", name: "Main", topology: { containers: [], nodes: [], edges: [] } }]
      },
      preview_layout: {
        page_id: "page_main",
        bounds: { x: 0, y: 0, w: 48, h: 48 },
        topology_fingerprint: "sha256:t",
        full_fingerprint: "sha256:f",
        containers: {},
        nodes: {},
        edges: {}
      },
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      },
      diff: {
        patch_summary: "No changes",
        bullet_lines: [],
        affected_elements: 0,
        has_destructive_deletes: false
      }
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Empty preview test" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));

    const card = await screen.findByTestId("ai-proposal-card");
    expect(screen.queryByTestId("canvas-preview-banner")).toBeNull();
    expect(within(card).queryByTestId("toggle-visual-preview")).toBeNull();
    expect(within(card).getByTestId("ai-empty-proposal-warning").textContent).toContain(
      "AI returned 0 diagram changes (empty preview)"
    );
    const approveBtn = within(card).getByRole("button", { name: /Approve & Commit/i }) as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(true);
    expect(screen.getByText("Application LB")).toBeTruthy();
    expect(screen.getByTestId("status-banner").textContent).toContain("empty preview");
    expect(commitSpy).not.toHaveBeenCalled();
  });

  it("hides preview banner, renders AI_EMPTY_PAGE_SYNTHESIS issue, disables commit, and updates status-banner on validation_failed", async () => {
    const client = createStubClient(true);
    const proposeSpy = vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_empty_failed",
      document_id: "aws_sample",
      status: "validation_failed",
      rounds_used: 2,
      requires_approval: true,
      committed: false,
      proposed_document: null,
      preview_layout: null,
      validation: {
        issues: [
          {
            severity: "error",
            code: "AI_EMPTY_PAGE_SYNTHESIS",
            message: "AI returned an empty topology (0 containers, 0 nodes, 0 operations) on an empty starter page."
          }
        ]
      },
      provenance: {
        document_id: "aws_sample",
        base_document_revision: 1,
        base_topology_fingerprint: "sha256:topo-1",
        provider_id: "mock",
        model_id: "mock-v1"
      }
    });
    const commitSpy = vi.spyOn(client, "commitAiProposal");

    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(screen.getByTestId("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Empty failed test" } });
    fireEvent.click(screen.getByText("Propose Semantic Patch"));
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));

    const card = await screen.findByTestId("ai-proposal-card");
    expect(screen.queryByTestId("canvas-preview-banner")).toBeNull();
    expect(within(card).queryByTestId("toggle-visual-preview")).toBeNull();
    expect(card.textContent).toContain("AI_EMPTY_PAGE_SYNTHESIS");
    const approveBtn = within(card).getByRole("button", { name: /Approve & Commit/i }) as HTMLButtonElement;
    expect(approveBtn.disabled).toBe(true);
    expect(screen.getByTestId("status-banner").textContent).toContain("failed validation (validation_failed)");
    expect(screen.getByText("Application LB")).toBeTruthy();
    expect(commitSpy).not.toHaveBeenCalled();
  });

  it("returns to Welcome Empty State, clears hash/drawers, and keeps saved canvas count when clicking prompt2aws Home icon", async () => {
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
      files: { "main.tf": 'resource "aws_vpc" "vpc_1" {}\n' },
      mapped_resources: ["aws_vpc.vpc_1"],
      unmapped_ids: [],
      warnings: [],
      requires_approval: true
    });
    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    expect(window.location.pathname).toBe("/docs/aws_sample");

    // Open a workbench tab first so Home must reset activeTab back to canvas -> WelcomeEmptyState.
    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Terraform/i }));
    expect(await screen.findByText(/requires_approval: true/)).toBeTruthy();
    expect(window.location.pathname).toBe("/docs/aws_sample/terraform");

    fireEvent.click(screen.getByRole("button", { name: "prompt2aws Home" }));

    expect(await screen.findByTestId("welcome-empty-state")).toBeTruthy();
    const homeBtnImg = screen.getByRole("button", { name: "prompt2aws Home" }).querySelector("img");
    expect(homeBtnImg?.getAttribute("src")).toContain("logo.svg");
    const heroLogo = screen.getByAltText("prompt2aws logo") as HTMLImageElement;
    expect(heroLogo.getAttribute("src")).toContain("logo.svg");
    expect(window.location.pathname).toBe("/home");
    expect(window.location.hash).toBe("");
    const docMenuBtn = screen.getByRole("button", { name: "Active architecture document" });
    expect(docMenuBtn.textContent).toContain("My Canvases (1)");

    // Saved canvas can still be reopened directly from the dropdown menu.
    fireEvent.click(docMenuBtn);
    fireEvent.click((await screen.findAllByText("AWS Sample Architecture"))[0]);
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();

    // Auto-Layout inside Canvas Tools menu must render its own node-connector icon distinct from AI Architect sparkles.
    const aiIconPath = screen.getByTestId("dock-ai").querySelector("path")?.getAttribute("d");
    fireEvent.click(screen.getByTestId("dock-tools"));
    const autoLayoutIconPath = screen.getByTestId("dock-auto-layout").querySelector("path")?.getAttribute("d");
    expect(aiIconPath).toBeTruthy();
    expect(autoLayoutIconPath).toBeTruthy();
    expect(autoLayoutIconPath).not.toBe(aiIconPath);
  });

  it("restores workbench tab from clean URL on reload, keeps /home empty, and syncs popstate", async () => {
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
      files: { "main.tf": 'resource "aws_vpc" "vpc_1" {}\n' },
      mapped_resources: ["aws_vpc.vpc_1"],
      unmapped_ids: [],
      warnings: [],
      requires_approval: true
    });

    window.history.replaceState(null, "", "/docs/aws_sample/terraform");
    const { unmount } = render(<App client={client} />);
    expect(await screen.findByText(/requires_approval: true/)).toBeTruthy();
    expect(window.location.pathname).toBe("/docs/aws_sample/terraform");

    // Browser Back/Forward popstate switches back to canvas without reloading
    act(() => {
      window.history.replaceState(null, "", "/docs/aws_sample");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    unmount();

    // Reloading on /home stays on WelcomeEmptyState even when a user doc exists
    window.history.replaceState(null, "", "/home");
    render(<App client={client} />);
    expect(await screen.findByTestId("welcome-empty-state")).toBeTruthy();
    expect(window.location.pathname).toBe("/home");
  });
});
