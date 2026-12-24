import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiClientError } from "../api/client";
import type {
  ArchitectureDocument,
  LayoutResult,
  McpProposalSummaryDto,
  SseEnvelope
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

describe("App Workbench UI — Search, Pricing, Drift & Lifecycle", () => {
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
    expect(await within(inspector).findByDisplayValue("Application LB")).toBeTruthy();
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
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Pricing/i }));

    const skuInput = await screen.findByTestId("pricing-sku-alb");
    const qtyInput = screen.getByTestId("pricing-qty-alb");
    fireEvent.change(skuInput, { target: { value: "bad.sku" } });
    const dashEvt = new KeyboardEvent("keydown", { key: "-", bubbles: true, cancelable: true });
    qtyInput.dispatchEvent(dashEvt);
    expect(dashEvt.defaultPrevented).toBe(true);
    fireEvent.change(qtyInput, { target: { value: "-5abc" } });
    expect((qtyInput as HTMLInputElement).value).toBe("5");
    expect(screen.getByTestId("pricing-whatif-badge")).toBeTruthy();

    fireEvent.change(qtyInput, { target: { value: "1000001" } });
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
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Drift/i }));

    // Reject oversized (> 512 KiB) upload cleanly.
    const bigFile = new File([new Uint8Array(513 * 1024)], "huge.tf", { type: "text/plain" });
    const uploadInput = await screen.findByTestId("drift-file-upload");
    fireEvent.change(uploadInput, { target: { files: [bigFile] } });
    expect(await screen.findByText(/exceeds 512 KiB/i)).toBeTruthy();

    // Switch to Workspace File tab, verify file listing, compare workspace file and approve sync.
    fireEvent.click(screen.getByRole("button", { name: /Workspace File/i }));
    const select = await screen.findByTestId("drift-workspace-select");
    expect(select.textContent).toContain("terraform/main.tf");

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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
    fireEvent.click(await screen.findByTestId("open-spec-editor-btn"));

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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    vi.spyOn(client, "proposeAiEdit").mockResolvedValue({
      proposal_id: "prop_b7_multi",
      document_id: "aws_sample",
      status: "ready_for_approval",
      resolved_intent: "generate",
      intent_reason: "explicit_new_prompt",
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
    fireEvent.change(await screen.findByLabelText("AI Prompt"), { target: { value: "Build multi-page edge + data" } });
    fireEvent.click(screen.getByRole("button", { name: /Propose Semantic Patch/i }));
    expect((await screen.findByTestId("proposal-intent-badge")).textContent).toBe("New Canvas");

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
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).toContain("Second Architecture");
      expect(screen.getByRole("button", { name: /Active architecture document/i }).textContent).not.toMatch(/\(r\d+\)/);
    });
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-document-revision")).toBe("2");
    const firstToastSet = await screen.findAllByTestId("toast-item");
    expect(firstToastSet.some((el) => el.textContent?.includes('Deleted canvas "AWS Sample Architecture"'))).toBe(
      true
    );

    // Delete the final remaining user doc -> stays on blank live canvas.
    fireEvent.click(screen.getByRole("button", { name: /Active architecture document/i }));
    fireEvent.click(await screen.findByRole("button", { name: "Delete Second Architecture" }));
    fireEvent.click(screen.getByRole("button", { name: "Confirm Delete" }));

    await waitFor(() => expect(approvalSpy).toHaveBeenCalledWith("doc_second", 2));
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-blank-home")).toBe("true");
    expect(screen.queryByTestId("welcome-empty-state")).toBeNull();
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
        expires_at_epoch_secs: 4_102_444_800,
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
      expires_at_epoch_secs: 4_102_444_800,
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

    expect(await screen.findByTestId("dock-tools-mcp-badge")).toHaveProperty("textContent", "1");
    fireEvent.click(screen.getByTestId("dock-tools"));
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
        expires_at_epoch_secs: 4_102_444_800,
        actor: "mcp-agent:windsurf",
        diff: { patch_summary: "Delete ALB", deleted: 1, has_destructive_deletes: true }
      }
    ];
    fireEvent.click(screen.getByTestId("dock-tools"));
    fireEvent.click(await screen.findByTestId("mcp-inbox-button"));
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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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
    const client = createStubClient(true, [TEST_MOCK_MODEL]);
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

    fireEvent.click(await openDockPanelItem("dock-ai"));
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

    // Open a workbench tab first so Home must reset activeTab back to canvas -> blank live canvas.
    fireEvent.click(screen.getByTestId("workbench-tools-trigger"));
    fireEvent.click(await screen.findByRole("menuitem", { name: /^Terraform/i }));
    expect(await screen.findByText(/Terraform HCL Baseline/i)).toBeTruthy();
    expect(window.location.pathname).toBe("/docs/aws_sample/terraform");

    fireEvent.click(screen.getByRole("button", { name: "prompt2aws Home" }));

    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-blank-home")).toBe("true");
    expect(await screen.findByTestId("page-tabs-bar")).toBeTruthy();
    expect(screen.queryByTestId("welcome-empty-state")).toBeNull();
    const homeBtnImg = screen.getByRole("button", { name: "prompt2aws Home" }).querySelector("img");
    expect(homeBtnImg?.getAttribute("src")).toContain("logo.svg");
    expect(window.location.pathname).toBe("/home");
    expect(window.location.hash).toBe("");
    const docMenuBtn = screen.getByRole("button", { name: "Active architecture document" });
    expect(docMenuBtn.textContent).toContain("My Canvases (1)");

    // Saved canvas can still be reopened directly from the dropdown menu.
    fireEvent.click(docMenuBtn);
    fireEvent.click((await screen.findAllByText("AWS Sample Architecture"))[0]);
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();

    // Auto-Layout inside Canvas Tools menu must render its own node-connector icon distinct from AI Architect sparkles.
    fireEvent.click(screen.getByTestId("dock-panel"));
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
    expect(await screen.findByText(/Terraform HCL Baseline/i)).toBeTruthy();
    expect(window.location.pathname).toBe("/docs/aws_sample/terraform");

    // Browser Back/Forward popstate switches back to canvas without reloading
    act(() => {
      window.history.replaceState(null, "", "/docs/aws_sample");
      window.dispatchEvent(new PopStateEvent("popstate"));
    });
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    unmount();

    // Reloading on /home stays on blank live canvas even when a user doc exists
    window.history.replaceState(null, "", "/home");
    render(<App client={client} />);
    expect(await screen.findByTestId("architecture-canvas")).toBeTruthy();
    expect(screen.getByLabelText("Architecture Workspace").getAttribute("data-blank-home")).toBe("true");
    expect(screen.queryByTestId("welcome-empty-state")).toBeNull();
    expect(window.location.pathname).toBe("/home");
  });
});
