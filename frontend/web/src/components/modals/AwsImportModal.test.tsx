import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { WorkbenchApiPort } from "../../api/client";
import type { DiscoveryPreviewResponse } from "../../api/types";
import { AwsImportModal } from "./AwsImportModal";

afterEach(() => cleanup());

function makePreview(nodeCount = 1): DiscoveryPreviewResponse {
  return {
    api_version: "v1",
    provenance: { target_kind: "ministack", region: "us-east-1" },
    merge_summary: { added_nodes: nodeCount },
    unknown_resource_ids: [],
    partial_failures: [],
    validation: { issues: [] },
    proposed_document: {
      schema_version: 1,
      meta: { id: "d1", title: "D1", default_region: "us-east-1" },
      pages: [
        {
          id: "page_main",
          name: "Architecture",
          direction: "LR",
          profiles: ["aws"],
          topology: {
            containers: [],
            nodes: Array.from({ length: nodeCount }, (_, i) => ({
              id: `n${i + 1}`,
              label: `Node ${i + 1}`,
              catalog_ref: {
                catalog_id: "aws-icons",
                entry_id: "service:storage:s3",
                kind: "service",
                category: "storage",
                slug: "s3",
                asset: "icons/services/storage/s3.svg"
              }
            })),
            edges: [],
            annotations: []
          }
        }
      ]
    } as unknown as DiscoveryPreviewResponse["proposed_document"],
    requires_approval: true
  };
}

function mockApi(overrides: Partial<WorkbenchApiPort> = {}): WorkbenchApiPort {
  return {
    getTerraformBundle: vi.fn(),
    getIacBundle: vi.fn(),
    downloadIacBundleZip: vi.fn(),
    getPricingReport: vi.fn(),
    estimatePricingWhatIf: vi.fn(),
    runSimulation: vi.fn(),
    getDiscoveryTargets: vi.fn().mockResolvedValue({
      api_version: "v1",
      targets: [
        { target: "ministack-live", kind: "ministack", available: true, supports_local: true, capabilities: {} },
        { target: "aws-live", kind: "aws_live", available: true, supports_local: false, capabilities: {} }
      ],
      aws_profiles: [],
      credential_source: "unavailable",
      redacted_status: "missing",
      aws_sso_available: true
    }),
    runDiscoveryPreview: vi.fn().mockResolvedValue(makePreview(1)),
    startAwsSso: vi.fn(),
    pollAwsSso: vi.fn(),
    listAwsSsoRoles: vi.fn(),
    assumeAwsSsoRole: vi.fn(),
    clearAwsSsoSession: vi.fn().mockResolvedValue(undefined),
    listMcpProposals: vi.fn(),
    previewMcpProposal: vi.fn(),
    decideMcpProposal: vi.fn(),
    ...overrides
  } as unknown as WorkbenchApiPort;
}

describe("AwsImportModal", () => {
  it("switches between MiniStack (Local) and AWS Account tabs and runs MiniStack discovery", async () => {
    const api = mockApi();
    const onPreviewDiscovery = vi.fn();
    const onClose = vi.fn();

    render(
      <AwsImportModal
        open={true}
        api={api}
        activeDocId=""
        onPreviewDiscovery={onPreviewDiscovery}
        onClose={onClose}
      />
    );

    expect(screen.getByTestId("aws-import-tab-aws").getAttribute("data-active")).toBe("true");
    fireEvent.click(screen.getByTestId("aws-import-tab-ministack"));
    expect(screen.getByTestId("aws-import-tab-ministack").getAttribute("data-active")).toBe("true");
    expect((screen.getByTestId("aws-import-ministack-endpoint") as HTMLInputElement).value).toBe("http://localhost:4566");

    fireEvent.click(screen.getByTestId("aws-import-discover-btn"));
    await waitFor(() => expect(onPreviewDiscovery).toHaveBeenCalledTimes(1));
    expect(api.runDiscoveryPreview).toHaveBeenCalledWith({
      target: "ministack-live",
      ministackEndpoint: "http://localhost:4566",
      region: "us-east-1"
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("disables Discover Resources on AWS Account until keys are entered and submits manual credentials", async () => {
    const api = mockApi();
    const onPreviewDiscovery = vi.fn();
    const onClose = vi.fn();

    render(
      <AwsImportModal
        open={true}
        api={api}
        activeDocId=""
        onPreviewDiscovery={onPreviewDiscovery}
        onClose={onClose}
      />
    );

    const btn = screen.getByTestId("aws-import-discover-btn") as HTMLButtonElement;
    expect(btn.disabled).toBe(true);

    fireEvent.change(screen.getByTestId("aws-import-access-key"), { target: { value: "AKIAIOSFODNN7EXAMPLE" } });
    fireEvent.change(screen.getByTestId("aws-import-secret-key"), { target: { value: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY" } });
    fireEvent.change(screen.getByTestId("aws-import-session-token"), { target: { value: "tmp-token" } });
    expect(btn.disabled).toBe(false);

    fireEvent.click(btn);
    await waitFor(() => expect(onPreviewDiscovery).toHaveBeenCalledTimes(1));
    expect(api.runDiscoveryPreview).toHaveBeenCalledWith({
      target: "aws-live",
      region: "us-east-1",
      accessKeyId: "AKIAIOSFODNN7EXAMPLE",
      secretAccessKey: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
      sessionToken: "tmp-token"
    });
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("completes AWS SSO device flow and sends awsSessionId without raw keys", async () => {
    const api = mockApi({
      startAwsSso: vi.fn().mockResolvedValue({
        device_session_id: "dev-1",
        user_code: "AB-CD",
        verification_uri: "https://device.sso.us-east-1.amazonaws.com/",
        verification_uri_complete: "https://device.sso.us-east-1.amazonaws.com/?user_code=AB-CD",
        expires_in_secs: 600,
        interval_secs: 1
      }),
      pollAwsSso: vi.fn().mockResolvedValue({
        api_version: "v1",
        outcome: {
          status: "authorized",
          accounts: [{ account_id: "123456789012", account_name: "Prod" }]
        }
      }),
      listAwsSsoRoles: vi.fn().mockResolvedValue([
        { account_id: "123456789012", role_name: "AdministratorAccess" }
      ]),
      assumeAwsSsoRole: vi.fn().mockResolvedValue({
        aws_session_id: "aws-sess-1",
        account_id: "123456789012",
        role_name: "AdministratorAccess",
        access_key_id_masked: "ASIA••••WXYZ",
        expires_at_epoch_secs: 1893456000
      })
    });
    const onPreviewDiscovery = vi.fn();
    const onClose = vi.fn();
    vi.spyOn(window, "open").mockImplementation(() => null);

    render(
      <AwsImportModal
        open={true}
        api={api}
        activeDocId=""
        onPreviewDiscovery={onPreviewDiscovery}
        onClose={onClose}
      />
    );

    fireEvent.click(screen.getByTestId("aws-sso-open-btn"));
    fireEvent.change(screen.getByTestId("aws-sso-start-url"), {
      target: { value: "https://d-123456.awsapps.com/start" }
    });
    fireEvent.click(screen.getByTestId("aws-sso-start-btn"));

    await waitFor(() => expect(screen.getByTestId("aws-sso-status")).toBeTruthy(), { timeout: 4000 });
    expect(screen.getByTestId("aws-sso-status").textContent).toContain("Signed in via AWS SSO");

    fireEvent.click(screen.getByTestId("aws-import-discover-btn"));
    await waitFor(() => expect(onPreviewDiscovery).toHaveBeenCalledTimes(1));
    expect(api.runDiscoveryPreview).toHaveBeenCalledWith({
      target: "aws-live",
      region: "us-east-1",
      awsSessionId: "aws-sess-1"
    });
  });
});
