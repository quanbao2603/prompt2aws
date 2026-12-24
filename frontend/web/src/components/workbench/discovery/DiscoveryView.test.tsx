import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { WorkbenchApiPort } from "../../../api/client";
import type { ArchitectureDocument, DocumentSummary, DiscoveryPreviewResponse } from "../../../api/types";
import { DiscoveryWorkbenchView } from "./DiscoveryView";

afterEach(() => {
  cleanup();
});

function makeDoc(): ArchitectureDocument {
  return {
    schema_version: 1,
    document_revision: 1,
    meta: { id: "discovered_us_east_1", title: "Discovered AWS Architecture", default_region: "us-east-1" },
    pages: [
      {
        id: "page_main",
        name: "Architecture",
        direction: "LR",
        profiles: ["aws"],
        topology: {
          containers: [
            { id: "vpc_main", kind: "vpc", label: "Prod VPC", parent: null } as never
          ],
          nodes: [
            {
              id: "node_alb",
              kind: "service",
              label: "Public ALB",
              parent: "vpc_main",
              catalog_ref: { catalog_id: "aws-icons", entry_id: "service:networking:elb", kind: "service", slug: "alb" },
              aws_ref: { arn: "arn:aws:elasticloadbalancing:us-east-1:123:loadbalancer/app/alb/1" }
            } as never,
            {
              id: "node_s3",
              kind: "service",
              label: "Assets Bucket",
              catalog_ref: { catalog_id: "aws-icons", entry_id: "service:storage:s3", kind: "service", slug: "s3" },
              aws_ref: { resource_id: "assets-bucket-prod" }
            } as never
          ],
          edges: [
            { id: "e1", from: "node_alb", to: "node_s3", relation: "traffic" }
          ],
          annotations: []
        },
        layout_overrides: {}
      }
    ]
  };
}

function makePreview(): DiscoveryPreviewResponse {
  return {
    api_version: "v1",
    scan_id: "scan-ui-001",
    truncated_at_limit: false,
    capabilities_snapshot: {
      s3: { can_discover: true, can_render: true },
      ec2: { can_discover: true, can_render: true },
      aurora: { can_discover: true, can_render: true }
    },
    provenance: { scan_id: "scan-ui-001", target_kind: "mock", region: "us-east-1" },
    merge_summary: {
      added_nodes: ["node_alb"],
      matched_existing_nodes: ["node_s3"],
      stale_candidates: ["old_rds"],
      preserved_pinned_overrides: 2
    },
    unknown_resource_ids: [],
    partial_failures: [],
    validation: { issues: [] },
    proposed_document: makeDoc(),
    requires_approval: true
  };
}

function makeApi(preview: DiscoveryPreviewResponse): WorkbenchApiPort {
  return {
    getDiscoveryTargets: vi.fn().mockResolvedValue({
      api_version: "v1",
      targets: [
        {
          target: "mock",
          kind: "mock",
          available: true,
          supports_local: true,
          capabilities: {
            s3: { can_discover: true, can_render: true },
            vpc: { can_discover: true, can_render: true }
          }
        },
        {
          target: "ministack-live",
          kind: "ministack",
          available: true,
          supports_local: true,
          capabilities: { s3: { can_discover: true, can_render: true } }
        },
        {
          target: "aws-live",
          kind: "aws_live",
          available: true,
          supports_local: false,
          capabilities: { ec2: { can_discover: true, can_render: true }, s3: { can_discover: true, can_render: true } }
        }
      ],
      aws_profiles: ["p2a-readonly"],
      credential_source: "shared_credentials_file",
      redacted_status: "ok",
      aws_sso_available: true
    }),
    runDiscoveryPreview: vi.fn().mockResolvedValue(preview),
    testMinistackConnection: vi.fn().mockResolvedValue({
      api_version: "v1",
      reachable: true,
      endpoint: "http://127.0.0.1:4566",
      status_code: 200,
      latency_ms: 7,
      message: "MiniStack reachable (HTTP 200)"
    }),
    startAwsSso: vi.fn().mockResolvedValue({
      device_session_id: "dev_1",
      user_code: "ABCD-1234",
      verification_uri: "https://device.sso.us-east-1.amazonaws.com/",
      verification_uri_complete: "https://device.sso.us-east-1.amazonaws.com/?user_code=ABCD-1234",
      expires_in_secs: 600,
      interval_secs: 1
    }),
    pollAwsSso: vi.fn().mockResolvedValue({
      api_version: "v1",
      outcome: {
        status: "authorized",
        accounts: [{ account_id: "111122223333", account_name: "Prod" }]
      }
    }),
    listAwsSsoRoles: vi.fn().mockResolvedValue([
      { account_id: "111122223333", role_name: "ReadOnlyRole" }
    ]),
    assumeAwsSsoRole: vi.fn().mockResolvedValue({
      aws_session_id: "sso_sess_1",
      account_id: "111122223333",
      role_name: "ReadOnlyRole",
      access_key_id_masked: "ASIA****1234",
      expires_at_epoch_secs: 1800000000
    }),
    clearAwsSsoSession: vi.fn().mockResolvedValue(undefined)
  } as unknown as WorkbenchApiPort;
}

describe("DiscoveryWorkbenchView v2", () => {
  it("renders resource inventory table, status filters, filter input, stale labels, and capabilities tab", async () => {
    const preview = makePreview();
    const api = makeApi(preview);
    render(
      <DiscoveryWorkbenchView
        api={api}
        activeDocId="doc_main"
        onApproveDiscoveredDoc={vi.fn()}
        onPreviewOnCanvas={vi.fn()}
      />
    );

    await screen.findByTestId("discovery-svc-chip-s3");
    fireEvent.click(screen.getByTestId("discovery-svc-chip-s3"));
    fireEvent.click(screen.getByTestId("discovery-run-btn"));

    await waitFor(() => {
      expect(api.runDiscoveryPreview).toHaveBeenCalledWith(
        expect.objectContaining({
          target: "mock",
          region: "us-east-1",
          requestedServices: ["s3"]
        })
      );
    });

    const tbl = await screen.findByTestId("discovery-resources-table");
    expect(within(tbl).getByText("Public ALB")).toBeTruthy();
    expect(within(tbl).getByText("Assets Bucket")).toBeTruthy();
    expect(within(tbl).getAllByText("Prod VPC").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByTestId("discovery-stale-candidates").textContent).toContain("old_rds");

    fireEvent.click(screen.getByTestId("discovery-status-filter-matched"));
    expect(within(tbl).queryByText("Public ALB")).toBeNull();
    expect(within(tbl).getByText("Assets Bucket")).toBeTruthy();

    fireEvent.click(screen.getByTestId("discovery-status-filter-all"));
    fireEvent.change(screen.getByTestId("discovery-resource-filter"), { target: { value: "Assets" } });
    expect(within(tbl).queryByText("Public ALB")).toBeNull();
    expect(within(tbl).getByText("Assets Bucket")).toBeTruthy();

    fireEvent.click(screen.getByTestId("discovery-tab-capabilities"));
    expect(screen.getByTestId("discovery-json-view")).toBeTruthy();
  });

  it("runs offline mock scan from quick start button", async () => {
    const preview = makePreview();
    const api = makeApi(preview);
    render(<DiscoveryWorkbenchView api={api} activeDocId="" onApproveDiscoveredDoc={vi.fn()} />);
    fireEvent.click(await screen.findByTestId("discovery-quick-mock-btn"));
    await waitFor(() => {
      expect(api.runDiscoveryPreview).toHaveBeenCalledWith(
        expect.objectContaining({ target: "mock", region: "us-east-1" })
      );
    });
    expect(await screen.findByTestId("discovery-resources-table")).toBeTruthy();
  });

  it("tests MiniStack connection and shows reachability badge", async () => {
    const api = makeApi(makePreview());
    render(<DiscoveryWorkbenchView api={api} activeDocId="" onApproveDiscoveredDoc={vi.fn()} />);
    await screen.findByTestId("discovery-target-select");
    fireEvent.change(screen.getByTestId("discovery-target-select"), { target: { value: "ministack-live" } });
    fireEvent.change(screen.getByTestId("discovery-ministack-endpoint"), {
      target: { value: "http://127.0.0.1:4566" }
    });
    fireEvent.click(screen.getByTestId("discovery-test-ministack-btn"));
    const badge = await screen.findByTestId("discovery-ministack-health");
    expect(badge.textContent).toContain("Reachable");
    expect(api.testMinistackConnection).toHaveBeenCalledWith("http://127.0.0.1:4566");
  });

  it("forwards mergePageId (including __new_page__) on multi-page merge", async () => {
    const api = makeApi(makePreview());
    const multiDoc: ArchitectureDocument = {
      ...makeDoc(),
      meta: { id: "doc_multi", title: "Multi", default_region: "us-east-1" },
      pages: [
        { ...makeDoc().pages[0], id: "page_1", name: "Page 1" },
        { ...makeDoc().pages[0], id: "page_2", name: "Page 2", topology: { containers: [], nodes: [], edges: [], annotations: [] } }
      ]
    };
    render(
      <DiscoveryWorkbenchView
        api={api}
        activeDocId="doc_multi"
        activePageId="page_2"
        document={multiDoc}
        onApproveDiscoveredDoc={vi.fn()}
      />
    );
    await screen.findByTestId("discovery-target-select");
    fireEvent.click(screen.getByTestId("discovery-merge-checkbox"));
    fireEvent.change(screen.getByTestId("discovery-merge-page-select"), { target: { value: "__new_page__" } });
    fireEvent.click(screen.getByTestId("discovery-run-btn"));
    await waitFor(() => {
      expect(api.runDiscoveryPreview).toHaveBeenCalledWith(
        expect.objectContaining({
          mergeIntoDocumentId: "doc_multi",
          mergePageId: "__new_page__"
        })
      );
    });
  });

  it("allows custom executive project title and avoids document ID collision on save", async () => {
    const api = makeApi(makePreview());
    const onApprove = vi.fn();
    const existingDocs: DocumentSummary[] = [
      {
        id: "discovered_us_east_1",
        title: "Existing Scan",
        document_revision: 1,
        topology_fingerprint: "fp1",
        full_fingerprint: "ffp1"
      }
    ];
    render(
      <DiscoveryWorkbenchView
        api={api}
        activeDocId="doc_other"
        documents={existingDocs}
        onApproveDiscoveredDoc={onApprove}
      />
    );
    fireEvent.click(await screen.findByTestId("discovery-run-btn"));
    const titleInput = await screen.findByTestId("discovery-project-title-input");
    fireEvent.change(titleInput, { target: { value: "Production Core Scan" } });
    fireEvent.click(screen.getByTestId("discovery-approve-btn"));
    await waitFor(() => expect(onApprove).toHaveBeenCalledTimes(1));
    const saved = onApprove.mock.calls[0][0] as ArchitectureDocument;
    expect(saved.meta.title).toBe("Production Core Scan");
    expect(saved.meta.id).not.toBe("discovered_us_east_1");
    expect(saved.meta.id.startsWith("discovered_us_east_1_")).toBe(true);
  });

  it("auto-clears preview when switching to a different activeDocId", async () => {
    const api = makeApi(makePreview());
    const { rerender } = render(
      <DiscoveryWorkbenchView api={api} activeDocId="doc_a" onApproveDiscoveredDoc={vi.fn()} />
    );
    fireEvent.click(await screen.findByTestId("discovery-quick-mock-btn"));
    expect(await screen.findByTestId("discovery-resources-table")).toBeTruthy();

    rerender(
      <DiscoveryWorkbenchView api={api} activeDocId="doc_b" onApproveDiscoveredDoc={vi.fn()} />
    );
    expect(screen.queryByTestId("discovery-resources-table")).toBeNull();
    expect(screen.getByTestId("discovery-empty-state")).toBeTruthy();
  });

  it("supports inline AWS SSO login flow with zero password inputs and forwards awsSessionId", async () => {
    const api = makeApi(makePreview());
    const { container } = render(
      <DiscoveryWorkbenchView api={api} activeDocId="" onApproveDiscoveredDoc={vi.fn()} />
    );
    await screen.findByTestId("discovery-target-select");
    fireEvent.change(screen.getByTestId("discovery-target-select"), { target: { value: "aws-live" } });
    expect(container.querySelectorAll('input[type="password"]').length).toBe(0);
    expect(screen.queryByLabelText(/Access Key|Secret Key|Session Token/i)).toBeNull();

    fireEvent.click(screen.getByTestId("discovery-sso-toggle-btn"));
    fireEvent.change(screen.getByTestId("discovery-sso-start-url"), {
      target: { value: "https://d-123456.awsapps.com/start" }
    });
    fireEvent.click(screen.getByTestId("discovery-sso-start-btn"));

    const status = await screen.findByTestId("discovery-sso-status", undefined, { timeout: 4000 });
    expect(status.textContent).toContain("ReadOnlyRole");

    fireEvent.click(screen.getByTestId("discovery-run-btn"));
    await waitFor(() => {
      expect(api.runDiscoveryPreview).toHaveBeenCalledWith(
        expect.objectContaining({
          target: "aws-live",
          awsSessionId: "sso_sess_1"
        })
      );
    });
  });
});
