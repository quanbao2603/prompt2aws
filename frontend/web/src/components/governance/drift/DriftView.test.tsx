import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument, DriftCompareResponse } from "../../../api/types";
import { DriftWorkbenchView, type DriftViewApi } from "./DriftView";

afterEach(() => {
  cleanup();
});

function makeDoc(revision = 2): ArchitectureDocument {
  return {
    schema_version: 1,
    document_revision: revision,
    meta: { id: "doc_drift_v2", title: "Drift V2 Test" },
    pages: [
      {
        id: "page_main",
        name: "Main",
        direction: "LR",
        profiles: ["aws"],
        topology: {
          containers: [
            { id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud", metadata: {} },
            { id: "vpc_main", kind: "vpc", label: "Main VPC", parent: "aws_cloud", metadata: {} }
          ],
          nodes: [
            {
              id: "alb_1",
              kind: "service",
              label: "Public ALB",
              parent: "aws_cloud",
              catalog_ref: {
                catalog_id: "aws-official",
                entry_id: "service:networking:elastic-load-balancing",
                kind: "service",
                slug: "elastic-load-balancing"
              },
              metadata: {}
            }
          ],
          edges: [],
          annotations: []
        },
        layout_overrides: {}
      }
    ]
  };
}

function makeCompareResp(overrides: Partial<DriftCompareResponse> = {}): DriftCompareResponse {
  return {
    proposal_id: "prop_drift_1",
    document_id: "doc_drift_v2",
    document_revision: 2,
    requires_approval: true,
    approval_token: { token_id: "tok_1", signature: "sig_1" },
    base_topology_fingerprint: "sha256:base",
    source_kind: "terraform",
    source_rel_path: "infra/main.tf",
    source_content: 'resource "aws_s3_bucket" "app_data" {}\n',
    diagram_to_iac_target_files: ["infra/providers.tf", "infra/variables.tf", "infra/main.tf", "infra/outputs.tf"],
    comparison: {
      import_preview: {
        source_kind: "terraform_hcl",
        source_id: "infra/main.tf",
        mapped_count: 1,
        unknown_resources: [],
        requires_approval: true,
        warnings: []
      },
      drift: {
        report_id: "drift_1",
        policy: "manual_approval_merge",
        diagram_id: "doc_drift_v2",
        diagram_revision: 2,
        diagram_topology_fingerprint: "sha256:base",
        source_kind: "terraform_source",
        source_id: "infra/main.tf",
        source_fingerprint: "sha256:src",
        items: [
          {
            identity_key: "tf:aws_lb.main",
            element_id: "tf_aws_lb_main",
            resource_type: "aws_lb",
            kind: "added_in_source",
            severity: "medium",
            stale_candidate: false,
            field_diffs: [{ field: "resource", diagram_value: null, source_value: "main (aws_lb)" }],
            recommended_action: "Propose adding resource",
            requires_approval: true
          },
          {
            identity_key: "id:alb_1",
            element_id: "alb_1",
            resource_type: "alb",
            kind: "removed_from_source",
            severity: "high",
            stale_candidate: true,
            field_diffs: [{ field: "resource", diagram_value: "Public ALB (alb)", source_value: null }],
            recommended_action: "Marked stale_candidate",
            requires_approval: true
          }
        ],
        stale_candidates: ["alb_1"],
        suggested_matches: [
          {
            source_identity_key: "tf:aws_lb.main",
            source_element_id: "tf_aws_lb_main",
            source_resource_type: "aws_lb",
            source_label: "main",
            diagram_element_id: "alb_1",
            diagram_identity_key: "id:alb_1",
            diagram_resource_type: "alb",
            diagram_label: "Public ALB",
            is_container: false,
            suggested_terraform_address: "aws_lb.main",
            confidence: "high",
            reason: "same aws_lb resource type"
          }
        ],
        in_sync_count: 3,
        requires_approval: true
      },
      source_to_diagram_proposal: {
        proposal_id: "prop_s2d_1",
        document_id: "doc_drift_v2",
        document_revision: 2,
        requires_approval: true,
        layout_pins_preserved: true,
        stale_candidates_preserved: ["alb_1"],
        topology_patch: {
          summary: "Sync 2 items",
          operations: [
            { op: "add_container", container: { id: "vpc_main", kind: "vpc", label: "Main VPC" } },
            { op: "add_node", node: { id: "alb_main", label: "Public ALB", parent: "vpc_main" } },
            { op: "add_edge", edge: { id: "e1", from: "alb_main", to: "vpc_main", relation: "traffic" } }
          ]
        }
      },
      diagram_to_iac_proposal: {
        proposal_id: "prop_d2i_1",
        document_id: "doc_drift_v2",
        document_revision: 2,
        requires_approval: true,
        presentation_only_skipped: false,
        operations: [],
        proposed_hcl_preview: 'resource "aws_s3_bucket" "app_data" {}\n'
      }
    },
    ...overrides
  };
}

function makeDriftApi() {
  const fns = {
    compareDrift: vi.fn(),
    compareDriftCloud: vi.fn(),
    listWorkspaceIacFiles: vi.fn(),
    readWorkspaceIacFile: vi.fn(),
    compareDriftPath: vi.fn(),
    applyDriftSync: vi.fn(),
    applyTopologyPatch: vi.fn(),
    previewDriftToDiagram: vi.fn(),
    importIacPreview: vi.fn(),
    getDiscoveryTargets: vi.fn()
  };
  fns.compareDrift.mockResolvedValue(makeCompareResp());
  fns.compareDriftCloud.mockResolvedValue(
    makeCompareResp({
      source_kind: "ministack",
      source_id: "ministack:us-east-1:doc_drift_v2",
      diagram_to_iac_target_files: []
    })
  );
  fns.listWorkspaceIacFiles.mockResolvedValue([
    { rel_path: "artifacts/verification/noisy.tf", size_bytes: 12, extension: "tf" },
    { rel_path: "terraform/main.tf", size_bytes: 44, extension: "tf" }
  ]);
  fns.readWorkspaceIacFile.mockResolvedValue({
    rel_path: "terraform/main.tf",
    source_kind: "terraform",
    content: 'resource "aws_s3_bucket" "from_workspace" {}\n'
  });
  fns.compareDriftPath.mockResolvedValue(
    makeCompareResp({
      source_rel_path: "terraform/main.tf",
      source_content: 'resource "aws_s3_bucket" "synced_workspace" {}\n'
    })
  );
  fns.applyDriftSync.mockResolvedValue({ applied: true, written_path: "terraform/main.tf" });
  fns.applyTopologyPatch.mockResolvedValue({ document: makeDoc(3) });
  fns.getDiscoveryTargets.mockResolvedValue({
    api_version: "v1",
    targets: [],
    aws_profiles: ["default"],
    credential_source: "local",
    redacted_status: "ok"
  });
  return { fns, api: fns as unknown as DriftViewApi };
}

describe("DriftWorkbenchView simplified 3-tab UX", () => {
  it("shows 3-step quick-start guide and quick-try buttons before comparing", async () => {
    const { fns, api } = makeDriftApi();
    render(<DriftWorkbenchView api={api} docId="doc_drift_v2" document={makeDoc()} />);

    expect(screen.getByText(/Quick Start: 3 Steps to Sync Architecture Drift/i)).toBeTruthy();
    fireEvent.click(screen.getByTestId("drift-quick-try-cloud"));
    await waitFor(() => {
      expect(fns.compareDriftCloud).toHaveBeenCalledWith("doc_drift_v2", {
        target: "mock",
        region: "us-east-1",
        policy: "manual_approval_merge"
      });
    });
  });

  it("auto-loads workspace file preview, sorts IaC first, and compares with topbar Compare File", async () => {
    const { fns, api } = makeDriftApi();
    render(<DriftWorkbenchView api={api} docId="doc_drift_v2" document={makeDoc()} />);

    fireEvent.click(screen.getByRole("button", { name: /Workspace File/i }));
    const select = await screen.findByTestId("drift-workspace-select");
    expect(select.querySelector("option")?.textContent).toBe("terraform/main.tf");

    // Auto-loads selected workspace file content into read-only viewer
    await waitFor(() => {
      expect(fns.readWorkspaceIacFile).toHaveBeenCalledWith("terraform/main.tf");
    });
    const viewer = screen.getByLabelText("Workspace IaC File Content") as HTMLTextAreaElement;
    await waitFor(() => {
      expect(viewer.value).toContain("from_workspace");
    });

    fireEvent.click(screen.getByTestId("drift-compare-path-btn"));
    await waitFor(() => {
      expect(fns.compareDriftPath).toHaveBeenCalledWith("doc_drift_v2", {
        rel_path: "terraform/main.tf",
        source_kind: "terraform",
        policy: "manual_approval_merge"
      });
    });
    await waitFor(() => {
      expect(viewer.value).toContain("synced_workspace");
    });
  });

  it("hides IaC upload/format controls on AWS / MiniStack tab and runs topbar Compare Live Cloud", async () => {
    const { fns, api } = makeDriftApi();
    render(<DriftWorkbenchView api={api} docId="doc_drift_v2" document={makeDoc()} />);

    expect(screen.getByLabelText("IaC Source Format")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Upload IaC/i })).toBeTruthy();

    fns.compareDriftCloud.mockResolvedValueOnce(
      makeCompareResp({ source_kind: "aws_account", source_id: "aws-live:us-east-1", diagram_to_iac_target_files: [] })
    );
    fireEvent.click(screen.getByRole("button", { name: /AWS \/ MiniStack/i }));
    expect(screen.queryByLabelText("IaC Source Format")).toBeNull();
    expect(screen.queryByRole("button", { name: /Upload IaC/i })).toBeNull();

    fireEvent.click(screen.getByTestId("drift-compare-cloud-btn"));
    await waitFor(() => {
      expect(fns.compareDriftCloud).toHaveBeenCalledWith("doc_drift_v2", {
        target: "ministack",
        region: "us-east-1",
        policy: "manual_approval_merge",
        ministack_endpoint: "http://localhost:4566"
      });
    });
  });

  it("shows exact Terraform target files and blocks Diagram -> IaC for CloudFormation and Live Cloud", async () => {
    const { fns, api } = makeDriftApi();
    render(<DriftWorkbenchView api={api} docId="doc_drift_v2" document={makeDoc()} />);

    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() => {
      expect(screen.getByText("In Sync: 3")).toBeTruthy();
    });

    fireEvent.click(screen.getByRole("button", { name: /Diagram -> IaC Proposal/i }));
    expect(screen.getByText("Files to be written atomically (4)")).toBeTruthy();
    expect(screen.getByText("infra/main.tf")).toBeTruthy();

    fns.compareDrift.mockResolvedValueOnce(
      makeCompareResp({ source_kind: "cloudformation_template", diagram_to_iac_target_files: [] })
    );
    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() => {
      expect(screen.getByText(/Diagram → IaC disk write supports Terraform HCL/i)).toBeTruthy();
    });
    expect((screen.getByTestId("drift-apply-sync-btn") as HTMLButtonElement).disabled).toBe(true);

    fns.compareDriftCloud.mockResolvedValueOnce(
      makeCompareResp({ source_kind: "aws_account", source_id: "aws-live:us-east-1", diagram_to_iac_target_files: [] })
    );
    fireEvent.click(screen.getByRole("button", { name: /AWS \/ MiniStack/i }));
    fireEvent.click(screen.getByTestId("drift-compare-cloud-btn"));
    await waitFor(() => {
      expect(fns.compareDriftCloud).toHaveBeenCalled();
    });
    fireEvent.click(screen.getByRole("button", { name: /Diagram -> IaC Proposal/i }));
    await waitFor(() => {
      expect(screen.getByText(/Read-only live cloud comparison/i)).toBeTruthy();
    });
    expect((screen.getByTestId("drift-apply-sync-btn") as HTMLButtonElement).disabled).toBe(true);
  });

  it("clears state on doc switch, prevents duplicate apply, supports Link/filters/highlight and inline format switch", async () => {
    const { fns, api } = makeDriftApi();
    const onDocMutated = vi.fn();
    const onHighlightNodes = vi.fn();
    const onJumpToCanvas = vi.fn();
    const confirmSpy = vi.spyOn(window, "confirm");

    const { rerender } = render(
      <DriftWorkbenchView
        api={api}
        docId="doc_drift_v2"
        document={makeDoc()}
        onDocMutated={onDocMutated}
        onHighlightNodes={onHighlightNodes}
        onJumpToCanvas={onJumpToCanvas}
      />
    );

    const area = screen.getByLabelText("External IaC Source Content") as HTMLTextAreaElement;
    fireEvent.change(area, { target: { value: 'resource "aws_sqs_queue" "custom" {}' } });
    fireEvent.change(screen.getByLabelText("IaC Source Format"), { target: { value: "cloudformation" } });
    expect(confirmSpy).not.toHaveBeenCalled();
    expect(area.value).toContain("custom");
    expect(screen.getByText(/Switched format to/i)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep current" }));
    confirmSpy.mockRestore();

    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() => {
      expect(screen.getByText(/Suggested Resource Matches \(1\)/i)).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("drift-highlight-alb_1"));
    expect(onHighlightNodes).toHaveBeenCalledWith(["alb_1"]);
    expect(onJumpToCanvas).toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /^Added \(1\)$/i }));
    expect(screen.getAllByText("tf:aws_lb.main").length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText("id:alb_1")).toBeNull();

    fireEvent.click(screen.getByTestId("drift-link-suggestion-alb_1"));
    await waitFor(() => {
      expect(fns.applyTopologyPatch).toHaveBeenCalledTimes(1);
    });
    const patchPayload = fns.applyTopologyPatch.mock.calls[0][1];
    expect(patchPayload.expected_document_revision).toBe(2);
    expect(patchPayload.patch.patch_kind).toBe("topology");
    expect(patchPayload.patch.operations[0].op).toBe("update_node");
    expect(patchPayload.patch.operations[0].id).toBe("alb_1");
    expect(patchPayload.patch.operations[0].changes.iac.resource_type).toBe("aws_lb");
    expect(patchPayload.patch.operations[0].changes.iac.resource_name).toBe("main");
    await waitFor(() => {
      expect(onDocMutated).toHaveBeenCalledTimes(1);
      expect(fns.compareDrift).toHaveBeenCalledTimes(2);
    });

    fireEvent.click(screen.getByRole("button", { name: /IaC -> Diagram Proposal/i }));
    expect(screen.getByText("+ Container")).toBeTruthy();
    expect(screen.getByText("View raw TopologyPatch JSON")).toBeTruthy();
    fireEvent.click(screen.getByTestId("drift-apply-sync-btn"));
    await waitFor(() => {
      expect((screen.getByTestId("drift-apply-sync-btn") as HTMLButtonElement).disabled).toBe(true);
    });

    // Switch docId -> state resets cleanly
    rerender(<DriftWorkbenchView api={api} docId="doc_other" document={makeDoc()} />);
    expect(screen.queryByText("In Sync: 3")).toBeNull();
    expect(screen.getByText(/Quick Start: 3 Steps/i)).toBeTruthy();
  });

  it("forwards selected page_id in multi-page mode and supports highlight/link on page_2 elements", async () => {
    const { fns, api } = makeDriftApi();
    const onSelectPage = vi.fn();
    const onHighlightNodes = vi.fn();
    const onJumpToCanvas = vi.fn();
    const multiDoc = makeDoc();
    multiDoc.pages.push({
      id: "page_2",
      name: "Data Tier",
      direction: "LR",
      profiles: ["aws"],
      topology: {
        containers: [{ id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud", metadata: {} }],
        nodes: [
          {
            id: "s3_page2",
            kind: "service",
            label: "Data Bucket",
            parent: "aws_cloud",
            catalog_ref: {
              catalog_id: "aws-official",
              entry_id: "service:storage:s3",
              kind: "service",
              slug: "s3"
            },
            metadata: {}
          }
        ],
        edges: [],
        annotations: []
      },
      layout_overrides: {}
    } as any);

    fns.compareDrift.mockResolvedValueOnce(
      makeCompareResp({
        comparison: {
          ...makeCompareResp().comparison,
          drift: {
            ...makeCompareResp().comparison.drift,
            items: [
              {
                identity_key: "id:s3_page2",
                element_id: "s3_page2",
                resource_type: "s3",
                kind: "removed_from_source",
                severity: "high",
                stale_candidate: true,
                field_diffs: [],
                recommended_action: "Protected stale candidate",
                requires_approval: true
              }
            ]
          }
        }
      })
    );

    render(
      <DriftWorkbenchView
        api={api}
        docId="doc_drift_v2"
        activePageId="page_2"
        document={multiDoc}
        onSelectPage={onSelectPage}
        onHighlightNodes={onHighlightNodes}
        onJumpToCanvas={onJumpToCanvas}
      />
    );

    const pageSelect = screen.getByTestId("drift-page-select") as HTMLSelectElement;
    expect(pageSelect.value).toBe("page_2");

    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() => {
      expect(fns.compareDrift).toHaveBeenCalledWith(
        "doc_drift_v2",
        expect.objectContaining({ page_id: "page_2" })
      );
    });

    // Highlight works for an element that lives on page_2 (not pages[0])
    const hlBtn = await screen.findByTestId("drift-highlight-s3_page2");
    fireEvent.click(hlBtn);
    expect(onSelectPage).toHaveBeenCalledWith("page_2");
    expect(onHighlightNodes).toHaveBeenCalledWith(["s3_page2"]);
    expect(onJumpToCanvas).toHaveBeenCalled();

    // Switching scope to All Pages omits page_id on next compare
    fireEvent.change(pageSelect, { target: { value: "" } });
    fireEvent.click(screen.getByRole("button", { name: /Compare Sources/i }));
    await waitFor(() =>
      expect(fns.compareDrift).toHaveBeenLastCalledWith(
        "doc_drift_v2",
        expect.not.objectContaining({ page_id: expect.anything() })
      )
    );
  });
});
