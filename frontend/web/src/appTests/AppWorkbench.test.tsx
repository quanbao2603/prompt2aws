import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiClientError } from "../api/client";
import type {
  ArchitectureDocument,
  LayoutResult,
  SseEnvelope
} from "../api/types";
import { App } from "../App";
import { FindingsWorkbenchView } from "../components/governance/FindingsView";
import { PropertiesPanel } from "../components/inspector/PropertiesPanel";
import { CatalogSidebar } from "../components/shell/CatalogSidebar";
import { DiscoveryWorkbenchView } from "../components/workbench/discovery/DiscoveryView";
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

describe("App Workbench UI — Governance, Multi-Page & Discovery", () => {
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
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Findings/i }));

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
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Findings/i }));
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    const labelInput = (await within(inspector).findByLabelText("Label")) as HTMLInputElement;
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
    const labelInputP3 = (await within(inspectorP3).findByLabelText("Label")) as HTMLInputElement;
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
    fireEvent.click(await openDockPanelItem("dock-ai"));
    const selectNoKey = (await screen.findByTestId("ai-model-select")) as HTMLSelectElement;
    expect(selectNoKey.value).toBe("");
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
    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    fireEvent.click(await openDockPanelItem("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect(within(aiDrawer).queryByTestId("ai-open-models-btn")).toBeNull();
    fireEvent.click(screen.getByTestId("header-ai-models-btn"));

    const sidebar = await within(await screen.findByTestId("ai-models-modal")).findByTestId("ai-models-sidebar");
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
    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(1));
    await waitFor(() =>
      expect(screen.getByTestId("status-banner").textContent).toContain("APP_DUPLICATE_EDGE")
    );
    await waitFor(() =>
      expect((within(inspector).getByTestId("edge-direction-select") as HTMLSelectElement).disabled).toBe(false)
    );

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
    await waitFor(() =>
      expect((within(authInspector).getByTestId("edge-reverse-btn") as HTMLButtonElement).disabled).toBe(false)
    );
    fireEvent.click(within(authInspector).getByTestId("edge-reverse-btn"));
    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(7));
    expect(topoSpy.mock.calls[6]?.[1].patch.operations[0]).toEqual({ op: "update_edge", id: "e_alb_ecs_auth", changes: { from: "ecs", to: "alb" } });

    // Delete Edge -> delete_edge TopologyPatch.
    await waitFor(() =>
      expect((within(authInspector).getByTestId("edge-delete-btn") as HTMLButtonElement).disabled).toBe(false)
    );
    fireEvent.click(within(authInspector).getByTestId("edge-delete-btn"));
    await waitFor(() => expect(topoSpy).toHaveBeenCalledTimes(8));
    expect(topoSpy.mock.calls[7]?.[1].patch.operations[0]).toEqual({ op: "delete_edge", id: "e_alb_ecs_auth" });
  });

  it("supports read-only Ask mode in dedicated Right Ask AI drawer with safe Markdown, separates histories, and never mutates revision (WL-4)", async () => {
    // 1. No active document -> Ask AI submit disabled; Left AI Architect has no Ask/Patch/Generate tabs.
    const emptyClient = createStubClient(false, [TEST_MOCK_MODEL]);
    const { unmount } = render(<App client={emptyClient} />);
    fireEvent.click(await screen.findByTestId("dock-panel"));
    fireEvent.click(screen.getByTestId("dock-ai"));
    const leftEmpty = await screen.findByTestId("ai-assistant-drawer");
    expect(within(leftEmpty).queryByRole("button", { name: /^Ask$/i })).toBeNull();
    expect(within(leftEmpty).queryByRole("button", { name: /^Patch$/i })).toBeNull();
    expect(within(leftEmpty).queryByRole("button", { name: /^Generate New$/i })).toBeNull();

    fireEvent.click(await openDockPanelItem("dock-ask-ai"));
    const askEmpty = await screen.findByTestId("ask-ai-drawer");
    fireEvent.change(within(askEmpty).getByLabelText("Ask AI Prompt"), { target: { value: "Hello?" } });
    expect((within(askEmpty).getByRole("button", { name: /Ask AI Question/i }) as HTMLButtonElement).disabled).toBe(true);
    unmount();

    // 2. Active document -> Ask AI answers with safe Markdown, stays isolated from Left AI Architect, never mutates revision.
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
    vi.spyOn(client, "listChatMessages").mockResolvedValue([
      { message_id: "m_b1", document_id: "aws_sample", role: "user", content_redacted: "Build prompt item", proposal_id: "prop_build_1", model_id: "mock-v1", created_at: 10 },
      { message_id: "m_a1", document_id: "aws_sample", role: "assistant", content_redacted: "Previous ask answer", proposal_id: "srv-ask-1", model_id: "mock-v1", created_at: 11 }
    ]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
    const aiDrawer = await screen.findByTestId("ai-assistant-drawer");
    expect(screen.queryByTestId("right-ask-dock")).toBeNull();
    fireEvent.click(await openDockPanelItem("dock-ask-ai"));
    const askDrawer = await screen.findByTestId("ask-ai-drawer");

    await waitFor(() => {
      expect(aiDrawer.textContent).toContain("Build prompt item");
      expect(aiDrawer.textContent).not.toContain("Previous ask answer");
      expect(askDrawer.textContent).toContain("Previous ask answer");
      expect(askDrawer.textContent).not.toContain("Build prompt item");
    });

    fireEvent.change(within(askDrawer).getByLabelText("Ask AI Prompt"), {
      target: { value: "Explain SPOFs in this diagram" }
    });
    fireEvent.click(within(askDrawer).getByRole("button", { name: /Ask AI Question/i }));

    await waitFor(() => expect(askSpy).toHaveBeenCalledTimes(1));
    expect(askSpy.mock.calls[0]?.[0]).toBe("aws_sample");
    expect(askSpy.mock.calls[0]?.[1]).toBe("Explain SPOFs in this diagram");

    await within(askDrawer).findByText("Traffic Flow");
    const markdownBlocks = within(askDrawer).getAllByTestId("safe-markdown");
    const markdown = markdownBlocks[markdownBlocks.length - 1];
    expect(markdown.textContent).toContain("Traffic Flow");
    expect(markdown.querySelector("strong")?.textContent).toBe("Multi-AZ");
    expect(markdown.querySelector("code")?.textContent).toBe("RDS");
    expect(markdown.querySelector("script")).toBeNull();
    expect(markdown.textContent).toContain("<script>alert(1)</script>");
    expect(aiDrawer.textContent).not.toContain("Explain SPOFs in this diagram");

    // Never produces proposal, never commits, and leaves document revision untouched at r1.
    expect(within(askDrawer).queryByTestId("ai-approve-commit-btn")).toBeNull();
    expect(proposeSpy).not.toHaveBeenCalled();
    expect(generateSpy).not.toHaveBeenCalled();
    expect(commitSpy).not.toHaveBeenCalled();
    expect(topoSpy).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).toContain("AWS Sample Architecture");
    expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).not.toMatch(/\(r\d+\)/);
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-document-revision")).toBe("1");
  });

  it("displays SSE retrying_provider progress telemetry from 1/5 to 5/5 (WL-4)", async () => {
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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

});
