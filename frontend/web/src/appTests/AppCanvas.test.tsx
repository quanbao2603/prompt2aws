import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiClientError, LocalCanvasApiClient } from "../api/client";
import type {
  ArchitectureDocument,
  LayoutResult,
  SessionModelProfile,
  SseEnvelope,
  TerraformBundle
} from "../api/types";
import { App } from "../App";
import {
  createStubClient,
  MOCK_DOC,
  MOCK_LAYOUT,
  openDockPanelItem,
  registerAppTestHooks,
  TEST_MOCK_MODEL
} from "./appTestHarness";

// Keep shared imports referenced cleanly without modifying test bodies.
void ApiClientError;
void openDockPanelItem;
void TEST_MOCK_MODEL;
registerAppTestHooks();

describe("App Workbench UI — Canvas, Samples & AI Models", () => {
  it("renders live blank canvas immediately on Home when workspace is empty", async () => {
    const client = createStubClient(false);
    render(<App client={client} />);

    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    expect(screen.queryByTestId("welcome-empty-state")).toBeNull();
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-blank-home")).toBe("true");
    expect(await screen.findByTestId("page-tabs-bar")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Active architecture document" }).textContent).toContain("My Canvases (0)");
    expect(screen.getByRole("button", { name: /Templates/i })).toBeTruthy();
    const headerEl = document.querySelector("header") as HTMLElement;
    expect(within(headerEl).getByRole("button", { name: /^Import/i })).toBeTruthy();
    expect(screen.getByTestId("header-ai-models-btn")).toBeTruthy();
    expect(screen.queryByText("local-only")).toBeNull();
    expect(within(headerEl).queryByTestId("mcp-inbox-button")).toBeNull();
  });

  it("loads AWS sample via toolbar and lazily creates a blank project when adding from Catalog on empty Home", async () => {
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

    const { unmount } = render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByRole("button", { name: /Templates/i }));
    fireEvent.click(await screen.findByRole("button", { name: /AWS Workload \(VPC \+ ALB \+ ECS \+ RDS\)/i }));

    await waitFor(() => expect(sampleSpy).toHaveBeenCalledWith("aws_workload_discovery"));
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    unmount();

    const blankClient = createStubClient(false);
    const blankSpy = vi.spyOn(blankClient, "createFromSample").mockResolvedValue({
      document: { ...MOCK_DOC, meta: { ...MOCK_DOC.meta, id: "my_aws_architecture", title: "My AWS Architecture" } },
      topology_fingerprint: "sha256:topo-blank",
      full_fingerprint: "sha256:full-blank",
      summary: {
        id: "my_aws_architecture",
        title: "My AWS Architecture",
        document_revision: 1,
        topology_fingerprint: "sha256:topo-blank",
        full_fingerprint: "sha256:full-blank"
      },
      version: {
        version_id: "ver_b1",
        document_revision: 1,
        actor: "web-user",
        summary: "Created blank",
        created_at_epoch_secs: 1700000000
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT]
    });
    const addSpy = vi.spyOn(blankClient, "addElementAtomic").mockResolvedValue({
      document: { ...MOCK_DOC, meta: { ...MOCK_DOC.meta, id: "my_aws_architecture", title: "My AWS Architecture" }, document_revision: 2 },
      topology_fingerprint: "sha256:topo-2",
      full_fingerprint: "sha256:full-2",
      summary: {
        id: "my_aws_architecture",
        title: "My AWS Architecture",
        document_revision: 2,
        topology_fingerprint: "sha256:topo-2",
        full_fingerprint: "sha256:full-2"
      },
      version: {
        version_id: "ver_b2",
        document_revision: 2,
        actor: "web-user",
        summary: "Added Lambda",
        created_at_epoch_secs: 1700000001
      },
      validation: { issues: [] },
      layouts: [MOCK_LAYOUT],
      added_id: "lambda_1",
      added_type: "node",
      added_edge_id: null
    });
    render(<App client={blankClient} />);
    await screen.findByTestId("architecture-canvas");
    fireEvent.click(screen.getByTestId("dock-panel"));
    fireEvent.click(await screen.findByTestId("panel-menu-catalog"));
    fireEvent.click(await screen.findByRole("button", { name: /Add AWS Lambda/i }));
    await waitFor(() => expect(blankSpy).toHaveBeenCalledWith("blank", { title: "My AWS Architecture" }));
    await waitFor(() => expect(addSpy).toHaveBeenCalledWith("my_aws_architecture", expect.objectContaining({ slug: "lambda" })));
  });

  it("enforces AI Preview -> Approve & Commit workflow (never auto-commits)", async () => {
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    expect(await screen.findByText(/Terraform HCL Baseline/i)).toBeTruthy();
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain('resource "aws_vpc" "vpc_1"'));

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

    // Open left AI Architect drawer (no inline Models/API Keys button) and open dedicated API Keys modal from header.
    fireEvent.click(await openDockPanelItem("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect(within(aiDrawer).queryByTestId("ai-open-models-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("header-ai-models-btn"));
    const modelsModal = await screen.findByTestId("ai-models-modal");
    const modelsSidebar = await within(modelsModal).findByTestId("ai-models-sidebar");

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

    // Close dedicated API Keys modal -> verify unified SINGLE Model dropdown in AI drawer has the new profile selected!
    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-close-btn"));
    expect(screen.queryByTestId("ai-models-modal")).toBeNull();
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
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).toContain("Core VPC Platform");
      expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).not.toMatch(/\(r\d+\)/);
    });
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-document-revision")).toBe("2");
  });

  it("renders visual diff preview overlay on canvas before commit and snaps back on toggle/Discard", async () => {
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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

    // Open left AI drawer (clean chat only) and open dedicated API Keys modal from header.
    fireEvent.click(await openDockPanelItem("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect(within(aiDrawer).queryByTestId("ai-open-models-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("header-ai-models-btn"));

    const modelsModal = await screen.findByTestId("ai-models-modal");
    const modelsSidebar = await within(modelsModal).findByTestId("ai-models-sidebar");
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

    // Delete model -> resets active selection back to empty state when returning to AI Architect.
    fireEvent.click(within(card).getByRole("button", { name: /Delete deepseek-chat/i }));
    await waitFor(() => expect(deleteSpy).toHaveBeenCalledWith("model_oai_1"));
    await waitFor(() => expect(screen.queryByTestId("session-model-model_oai_1")).toBeNull());

    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-close-btn"));
    const modelSelect = (await within(aiDrawer).findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(modelSelect.value).toBe("");
    expect(modelSelect.options[0]?.textContent).toContain("No models — click API Keys");
  });

  it("forwards active canvas selection to proposeAiEdit and renders live SSE ai_progress events", async () => {
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    const client = createStubClient(false, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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
    fireEvent.click(await openDockPanelItem("dock-ai"));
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

    // Idle state shows no starter prompt cards or footer notice, and Ctrl+Enter submits typed prompt.
    expect(within(aside).queryByText(/Starter Prompts/i)).toBeNull();
    expect(within(aside).queryByText(/Rust validates changes & previews diffs before commit/i)).toBeNull();
    const textarea = screen.getByLabelText("AI Prompt") as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: "Add Multi-AZ RDS PostgreSQL" } });
    fireEvent.keyDown(textarea, { key: "Enter", ctrlKey: true });
    await waitFor(() => expect(proposeSpy).toHaveBeenCalledTimes(1));

    // Toggle API key visibility inside dedicated API Keys modal.
    fireEvent.click(screen.getByTestId("header-ai-models-btn"));
    const modelsModal = await screen.findByTestId("ai-models-modal");
    const modelsSidebar = await within(modelsModal).findByTestId("ai-models-sidebar");
    const apiKeyInput = within(modelsSidebar).getByLabelText("API Key") as HTMLInputElement;
    expect(apiKeyInput.type).toBe("password");
    fireEvent.click(within(modelsSidebar).getByRole("button", { name: "Reveal secret" }));
    expect(apiKeyInput.type).toBe("text");
    fireEvent.click(within(modelsSidebar).getByRole("button", { name: "Hide secret" }));
    expect(apiKeyInput.type).toBe("password");
  });

  it("shows zero built-in models by default (empty state & submit guard) until a user adds a model", async () => {
    const client = createStubClient(true);
    const savedProfile: SessionModelProfile = {
      id: "model_custom_1",
      provider_preset: "OpenAI",
      protocol: "openai",
      model_id: "gpt-4.1-mini",
      base_url: "https://api.openai.com/v1/chat/completions",
      has_api_key: true,
      storage_mode: "memory"
    };
    vi.spyOn(client, "saveSessionModel").mockResolvedValue({
      model: savedProfile,
      models: [savedProfile]
    });
    render(<App client={client} />);
    await screen.findByTestId("architecture-canvas");

    fireEvent.click(await openDockPanelItem("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect(within(aiDrawer).queryByTestId("ai-open-models-btn")).toBeNull();

    // Default state has NO built-in models in ai-model-select and submit is disabled.
    const emptySelect = (await within(aiDrawer).findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(emptySelect.value).toBe("");
    expect(emptySelect.options).toHaveLength(1);
    expect(emptySelect.options[0]?.textContent).toContain("No models — click API Keys");
    expect(emptySelect.options[0]?.disabled).toBe(true);
    const submitBtn = within(aiDrawer).getByRole("button", {
      name: /Propose Semantic Patch/i
    }) as HTMLButtonElement;
    expect(submitBtn.disabled).toBe(true);

    // Open API Keys modal -> zero built-in cards, no Restore button, helpful empty state shown.
    fireEvent.click(screen.getByTestId("header-ai-models-btn"));
    const modelsModal = await screen.findByTestId("ai-models-modal");
    const modelsSidebar = await within(modelsModal).findByTestId("ai-models-sidebar");
    expect(within(modelsSidebar).getByText("Configured Models (0)")).toBeTruthy();
    expect(within(modelsSidebar).getByTestId("configured-models-empty")).toBeTruthy();
    expect(within(modelsSidebar).queryByTestId("model-card-builtin-mock")).toBeNull();
    expect(within(modelsSidebar).queryByTestId("model-card-builtin-ollama")).toBeNull();
    expect(within(modelsSidebar).queryByTestId("restore-builtin-models-btn")).toBeNull();

    // Add a custom model -> becomes active and enables AI prompt submission.
    fireEvent.change(within(modelsSidebar).getByLabelText("API Key"), {
      target: { value: "sk-openai-test-key" }
    });
    fireEvent.click(within(modelsSidebar).getByTestId("model-form-submit"));
    expect(await within(modelsSidebar).findByTestId("session-model-model_custom_1")).toBeTruthy();
    expect(within(modelsSidebar).getByText("Configured Models (1)")).toBeTruthy();
    expect(within(modelsSidebar).queryByTestId("configured-models-empty")).toBeNull();

    fireEvent.click(within(modelsSidebar).getByTestId("ai-models-close-btn"));
    const populatedSelect = (await within(aiDrawer).findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(populatedSelect.value).toBe("profile:model_custom_1");
    fireEvent.change(within(aiDrawer).getByLabelText("AI Prompt"), {
      target: { value: "Add CloudFront" }
    });
    expect(submitBtn.disabled).toBe(false);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain('resource "aws_vpc" "vpc_1"'));
    expect(tfSpy).toHaveBeenCalledWith("aws_sample");

    // Switch to CloudFormation YAML
    fireEvent.click(screen.getByTestId("iac-format-cloudformation"));
    await waitFor(() => expect(iacSpy).toHaveBeenCalledWith("aws_sample", "cloudformation"));
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("AWSTemplateFormatVersion: '2010-09-09'"));
    expect(screen.getByRole("button", { name: /Download template\.yaml/i })).toBeTruthy();

    // Switch to AWS CDK (TS) and switch file tabs
    fireEvent.click(screen.getByTestId("iac-format-cdk"));
    await waitFor(() => expect(iacSpy).toHaveBeenCalledWith("aws_sample", "cdk"));
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("import * as cdk from 'aws-cdk-lib';"));
    fireEvent.click(screen.getByRole("button", { name: "bin/app.ts" }));
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("new cdk.App();"));
  });

});
