import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { GovernanceApiPort } from "../../api/client";
import type { ArchitectureDocument, ArchitectureReviewBundle, DriftCompareResponse, WorkspaceWaiversResponse } from "../../api/types";
import { SafeMarkdown } from "../ai/ChatHistory";
import { QuickSearchModal } from "../canvas/overlays/QuickSearchModal";
import { DriftWorkbenchView } from "../governance/drift/DriftView";
import { FindingsWorkbenchView } from "../governance/FindingsView";

function makeBundle(waived: boolean): ArchitectureReviewBundle {
  return {
    review: {
      engine_version: "1.0",
      ruleset_version: "aws-wa/1.1",
      ruleset_hash: "sha256:rules",
      document_id: "doc_wp2",
      document_revision: 2,
      topology_fingerprint: "sha256:fp",
      strict_guardrails: false,
      guardrail_passed: true,
      summary: {
        total_findings: 1,
        open_count: waived ? 0 : 1,
        unknown_count: 0,
        waived_count: waived ? 1 : 0,
        expired_waivers_count: 0,
        not_applicable_count: 0,
        blocking_guardrails: 0,
        by_severity: { medium: 1 },
        by_pillar: { reliability: 1 }
      },
      findings: [
        {
          finding_id: "f_wp2_1",
          rule_id: "REL-ECS-MULTIAZ-001",
          pillar: "reliability",
          severity: "medium",
          status: waived ? "waived" : "open",
          affected_ids: ["ecs_1"],
          title: "Enable Multi-AZ",
          rationale: "Single AZ detected",
          evidence: [],
          remediation: [{ step: "Add second AZ" }],
          confidence: "high",
          source_fingerprint: "sha256:f",
          rule_version: "1.1",
          active_waiver_id: waived ? "wvr_1" : null
        }
      ]
    },
    pricing: {
      engine_version: "1.0",
      price_source: "offline",
      effective_date: "2026-01-01",
      ttl_days: 30,
      confidence: "high",
      currency: "USD",
      region: "us-east-1",
      document_id: "doc_wp2",
      document_revision: 2,
      topology_fingerprint: "sha256:fp",
      line_items: [],
      totals_by_container: {},
      total_monthly_usd_min: 10,
      total_monthly_usd_est: 20,
      total_monthly_usd_max: 30,
      unpriced_node_ids: []
    },
    markdown_report: "# Review"
  };
}

describe("M3B-WEB-P2 features", () => {
  it("W-P2-1: FindingsView manages workspace waivers with confirmation and refreshes review", async () => {
    let currentWaivers: WorkspaceWaiversResponse = {
      configured: true,
      default_waivers_file: ".prompt2aws/waivers.yaml",
      file_exists: false,
      waivers: []
    };
    const createWorkspaceWaiver = vi.fn(async (input) => {
      currentWaivers = {
        configured: true,
        default_waivers_file: ".prompt2aws/waivers.yaml",
        file_exists: true,
        waivers: [{
          waiver_id: "wvr_1",
          finding_id: input.finding_id,
          reason: input.reason,
          owner: input.owner,
          created_at_epoch_secs: 1700000000,
          expires_at_epoch_secs: input.expires_at_epoch_secs,
          approved_by: input.approved_by ?? "web_user",
          source_revision: input.source_revision ?? 2
        }]
      };
      return currentWaivers;
    });
    const deleteWorkspaceWaiver = vi.fn(async () => {
      currentWaivers = { ...currentWaivers, waivers: [] };
      return currentWaivers;
    });
    const api: GovernanceApiPort = {
      getReview: vi.fn(async () => ({
        document_id: "doc_wp2",
        document_revision: 2,
        bundle: makeBundle(currentWaivers.waivers.length > 0)
      })),
      previewFindingAutofix: vi.fn(),
      validateIac: vi.fn(async () => ({
        document_id: "doc_wp2",
        files_validated: 1,
        report: { valid: true, mode: "offline", files_hashes: {}, block_count: 1, resource_addresses: ["aws_ecs_service.web"], diagnostics: [] }
      })),
      compareDrift: vi.fn(),
      listWorkspaceIacFiles: vi.fn(async () => []),
      compareDriftPath: vi.fn(),
      applyDriftSync: vi.fn(),
      previewDriftToDiagram: vi.fn(),
      importIacPreview: vi.fn(),
      listWorkspaceWaivers: vi.fn(async () => currentWaivers),
      createWorkspaceWaiver,
      updateWorkspaceWaiver: vi.fn(),
      deleteWorkspaceWaiver
    };

    render(
      <FindingsWorkbenchView
        api={api}
        docId="doc_wp2"
        docRevision={2}
        onHighlightAffected={vi.fn()}
        onJumpToCanvas={vi.fn()}
      />
    );

    const waiveBtn = await screen.findByTestId("finding-waive-btn-f_wp2_1");
    fireEvent.click(waiveBtn);

    fireEvent.change(screen.getByTestId("waiver-owner-input"), { target: { value: "secops" } });
    fireEvent.change(screen.getByTestId("waiver-reason-input"), { target: { value: "Non-prod sandbox" } });
    expect((screen.getByTestId("waiver-save-btn") as HTMLButtonElement).disabled).toBe(true);

    fireEvent.click(screen.getByTestId("waiver-confirm-checkbox"));
    fireEvent.click(screen.getByTestId("waiver-save-btn"));

    await waitFor(() => expect(createWorkspaceWaiver).toHaveBeenCalledTimes(1));
    expect(await screen.findByTestId("waiver-row-wvr_1")).toBeTruthy();

    fireEvent.click(screen.getByTestId("waiver-delete-wvr_1"));
    fireEvent.click(screen.getByTestId("waiver-delete-confirm-wvr_1"));
    await waitFor(() => expect(deleteWorkspaceWaiver).toHaveBeenCalledWith("wvr_1", true, "doc_wp2"));
  });

  it("W-P2-2: QuickSearchModal searches across all pages, annotations, and workspace actions", async () => {
    const doc: ArchitectureDocument = {
      schema_version: 1,
      document_revision: 1,
      meta: { id: "d1", title: "Multi" },
      pages: [
        {
          id: "p1",
          name: "Edge",
          direction: "LR",
          topology: {
            containers: [],
            nodes: [{ id: "n1", kind: "service", label: "CloudFront", catalog_ref: { slug: "cloudfront" } }],
            edges: [],
            annotations: [{ id: "ann_1", kind: "note", text: "DMZ Note" }]
          }
        },
        {
          id: "p2",
          name: "Data",
          direction: "LR",
          topology: {
            containers: [],
            nodes: [{ id: "n2", kind: "service", label: "DynamoDB Orders", catalog_ref: { slug: "dynamodb" } }],
            edges: []
          }
        }
      ]
    };
    const onSwitchPage = vi.fn();
    const onSelectAndFocus = vi.fn();
    const runAction = vi.fn();
    const onClose = vi.fn();

    render(
      <QuickSearchModal
        open
        document={doc}
        activePageId="p1"
        layout={null}
        actions={[{ id: "action-auto-layout", label: "Auto-Layout", meta: "Action", run: runAction }]}
        onClose={onClose}
        onSwitchPage={onSwitchPage}
        onSelectAndFocus={onSelectAndFocus}
      />
    );

    expect(screen.getByTestId("quick-search-item-ann_1")).toBeTruthy();
    const input = screen.getByTestId("quick-search-input");
    fireEvent.change(input, { target: { value: "DynamoDB" } });
    fireEvent.click(screen.getByTestId("quick-search-item-n2"));

    await waitFor(() => expect(onSwitchPage).toHaveBeenCalledWith("p2"));
    await waitFor(() => expect(onSelectAndFocus).toHaveBeenCalledWith({ type: "node", id: "n2" }, null));

    fireEvent.change(input, { target: { value: "> auto" } });
    fireEvent.click(screen.getByTestId("quick-search-item-action-auto-layout"));
    expect(runAction).toHaveBeenCalledTimes(1);
  });

  it("W-P2-3: SafeMarkdown renders tables, numbered lists, and code copy button; DriftView previews on Canvas", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.assign(navigator, { clipboard: { writeText } });

    render(
      <SafeMarkdown
        text={[
          "| Tier | Service |",
          "| --- | --- |",
          "| Edge | **WAF** |",
          "",
          "1. First hop",
          "2. Second hop",
          "",
          "```hcl",
          "resource \"aws_s3_bucket\" \"b\" {}",
          "```"
        ].join("\n")}
      />
    );

    expect(screen.getByRole("table")).toBeTruthy();
    expect(screen.getByText("First hop")).toBeTruthy();
    fireEvent.click(screen.getByTestId("md-copy-code-btn"));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith('resource "aws_s3_bucket" "b" {}'));

    const cmp: DriftCompareResponse = {
      proposal_id: "prop_drift_1",
      document_id: "doc_wp2",
      document_revision: 1,
      requires_approval: true,
      approval_token: { sig: "ok" },
      base_topology_fingerprint: "sha256:base",
      comparison: {
        import_preview: { source_kind: "terraform", source_id: "web", mapped_count: 1, unknown_resources: [], requires_approval: true, warnings: [] },
        drift: {
          report_id: "dr1",
          policy: "manual_approval_merge",
          diagram_id: "doc_wp2",
          diagram_revision: 1,
          diagram_topology_fingerprint: "sha256:base",
          source_kind: "terraform",
          source_id: "web",
          source_fingerprint: "sha256:src",
          items: [],
          stale_candidates: [],
          in_sync_count: 0,
          requires_approval: true
        },
        source_to_diagram_proposal: {
          proposal_id: "prop_drift_1",
          document_id: "doc_wp2",
          document_revision: 1,
          requires_approval: true,
          layout_pins_preserved: true,
          stale_candidates_preserved: [],
          topology_patch: { summary: "Add SQS queue", operations: [] }
        },
        diagram_to_iac_proposal: {
          proposal_id: "prop_drift_1",
          document_id: "doc_wp2",
          document_revision: 1,
          requires_approval: true,
          presentation_only_skipped: true,
          operations: [],
          proposed_hcl_preview: ""
        }
      }
    };
    const onPreviewOnCanvas = vi.fn();
    const api: GovernanceApiPort = {
      getReview: vi.fn(),
      previewFindingAutofix: vi.fn(),
      validateIac: vi.fn(),
      compareDrift: vi.fn(async () => cmp),
      listWorkspaceIacFiles: vi.fn(async () => []),
      compareDriftPath: vi.fn(),
      applyDriftSync: vi.fn(),
      importIacPreview: vi.fn(),
      previewDriftToDiagram: vi.fn(),
      listWorkspaceWaivers: vi.fn(),
      createWorkspaceWaiver: vi.fn(),
      updateWorkspaceWaiver: vi.fn(),
      deleteWorkspaceWaiver: vi.fn()
    };
    const doc: ArchitectureDocument = {
      schema_version: 1,
      document_revision: 1,
      meta: { id: "doc_wp2", title: "Test" },
      pages: [{ id: "page_main", name: "Main", direction: "LR", topology: { containers: [], nodes: [], edges: [] } }]
    };

    render(
      <DriftWorkbenchView
        api={api}
        docId="doc_wp2"
        document={doc}
        topologyFingerprint="sha256:base"
        onPreviewOnCanvas={onPreviewOnCanvas}
      />
    );

    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() => expect(screen.getByText(/IaC -> Diagram Proposal/i)).toBeTruthy());
    fireEvent.click(screen.getByText(/IaC -> Diagram Proposal/i));
    fireEvent.click(screen.getByTestId("drift-preview-canvas-btn"));
    expect(onPreviewOnCanvas).toHaveBeenCalledTimes(1);
  });
});
