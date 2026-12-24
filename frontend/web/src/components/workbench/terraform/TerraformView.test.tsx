import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type {
  ArchitectureDocument,
  IacAiEnhanceResponse,
  TerraformBundle
} from "../../../api/types";
import { TerraformWorkbenchView, type TerraformViewProps } from "./TerraformView";

afterEach(() => {
  cleanup();
});

function makeDoc(): ArchitectureDocument {
  return {
    schema_version: 1,
    document_revision: 3,
    meta: { id: "doc_tf_v2", title: "TF Workbench Test", default_region: "us-east-1" },
    pages: [
      {
        id: "page_main",
        name: "Main",
        direction: "LR",
        profiles: ["aws"],
        topology: {
          containers: [],
          nodes: [
            {
              id: "n_s3",
              kind: "service",
              label: "Data Bucket",
              catalog_ref: { catalog_id: "c", entry_id: "e", kind: "service", slug: "s3" },
              metadata: {}
            },
            {
              id: "n_users",
              kind: "actor",
              label: "End Users",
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

function makeBundle(region = "us-east-1"): TerraformBundle {
  return {
    provenance: {
      generator_version: "p2a-iac/1",
      document_id: "doc_tf_v2",
      document_revision: 3,
      page_id: "page_main",
      topology_fingerprint: "sha256:tf",
      catalog_content_hash: "sha256:cat"
    },
    files: {
      "providers.tf": `provider "aws" {\n  region = "${region}"\n}\n`,
      "main.tf": `resource "aws_s3_bucket" "n_s3" {\n  bucket = "data"\n}\n`,
      "variables.tf": `variable "aws_region" {\n  default = "${region}"\n}\n`
    },
    mapped_resources: ["aws_s3_bucket.n_s3"],
    unmapped_ids: ["n_users"],
    warnings: [{ code: "SINGLE_AZ", element_id: "n_s3", message: "Consider Multi-AZ" }],
    requires_approval: true
  };
}

function makeApi(overrides: Partial<TerraformViewProps["api"]> = {}): TerraformViewProps["api"] {
  return {
    getTerraformBundle: vi.fn(async (_docId, settings) => makeBundle(settings?.region || "us-east-1")),
    getIacBundle: vi.fn(async () => makeBundle()),
    downloadIacBundleZip: vi.fn(async () => new Blob(["zip"], { type: "application/zip" })),
    downloadCustomIacZip: vi.fn(async () => new Blob(["custom-zip"], { type: "application/zip" })),
    enhanceIacWithAi: vi.fn(async (): Promise<IacAiEnhanceResponse> => ({
      request_id: "enh_1",
      provider_id: "mock",
      model_id: "mock-semantic-v1",
      format: "terraform",
      files: {
        ...makeBundle().files,
        "main.tf": 'resource "aws_s3_bucket" "n_s3" {\n  bucket = "data"\n  # AI enhanced hardening\n}\n'
      },
      changed_files: ["main.tf"],
      summary: "Hardened S3 bucket",
      highlights: ["Added retention and encryption guidance"],
      hcl_validation: {
        valid: true,
        mode: "offline-static",
        files_hashes: {},
        block_count: 2,
        resource_addresses: ["aws_s3_bucket.n_s3"],
        diagnostics: []
      },
      prompt_redactions: 0,
      output_redactions: 0,
      mode: "deterministic_mock",
      requires_approval: true
    })),
    validateIac: vi.fn(async () => ({
      document_id: "doc_tf_v2",
      files_validated: 3,
      report: {
        valid: false,
        mode: "offline-static",
        files_hashes: {},
        block_count: 2,
        resource_addresses: ["aws_s3_bucket.n_s3"],
        diagnostics: [
          { code: "HCL_WARN", severity: "warning", file: "main.tf", line: 2, message: "Check bucket naming" }
        ]
      }
    })),
    getPricingReport: vi.fn(),
    estimatePricingWhatIf: vi.fn(),
    runSimulation: vi.fn(),
    getDiscoveryTargets: vi.fn(),
    runDiscoveryPreview: vi.fn(),
    startAwsSso: vi.fn(),
    pollAwsSso: vi.fn(),
    listAwsSsoRoles: vi.fn(),
    assumeAwsSsoRole: vi.fn(),
    clearAwsSsoSession: vi.fn(),
    listMcpProposals: vi.fn(),
    previewMcpProposal: vi.fn(),
    decideMcpProposal: vi.fn(),
    ...overrides
  } as TerraformViewProps["api"];
}

describe("TerraformWorkbenchView v2 (4 upgrades)", () => {
  it("renders polished header without revision or yellow requires_approval badge", async () => {
    const api = makeApi();
    render(<TerraformWorkbenchView api={api} docId="doc_tf_v2" docRevision={3} document={makeDoc()} />);
    expect(await screen.findByText("Terraform HCL Baseline")).toBeTruthy();
    expect(screen.getByText(/Mapped: 1 · Unmapped: 1 · us-east-1/)).toBeTruthy();
    expect(screen.queryByText(/requires_approval: true/)).toBeNull();
    expect(screen.queryByText(/· r3/)).toBeNull();
  });

  it("Resources sub-tab lists mapped, unmapped, and warnings with View in Code & Highlight actions", async () => {
    const api = makeApi();
    const onHighlightNodes = vi.fn();
    const onJumpToCanvas = vi.fn();
    render(
      <TerraformWorkbenchView
        api={api}
        docId="doc_tf_v2"
        document={makeDoc()}
        onHighlightNodes={onHighlightNodes}
        onJumpToCanvas={onJumpToCanvas}
      />
    );
    await screen.findByText("Terraform HCL Baseline");
    fireEvent.click(screen.getByTestId("terraform-subtab-resources"));
    expect(screen.getByTestId("terraform-resources-tab")).toBeTruthy();
    expect(screen.getByText("aws_s3_bucket.n_s3")).toBeTruthy();
    expect(screen.getAllByText("End Users").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("Consider Multi-AZ")).toBeTruthy();

    fireEvent.click(screen.getByTestId("terraform-resource-highlight-n_users"));
    expect(onHighlightNodes).toHaveBeenCalledWith(["n_users"]);
    expect(onJumpToCanvas).toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("terraform-resource-open-aws_s3_bucket.n_s3"));
    expect(screen.getByTestId("terraform-subtab-code").getAttribute("aria-selected")).toBe("true");
  });

  it("Settings sub-tab regenerates code with custom overrides and Reset Defaults restores baseline", async () => {
    const api = makeApi();
    render(<TerraformWorkbenchView api={api} docId="doc_tf_v2" document={makeDoc()} />);
    await screen.findByText("Terraform HCL Baseline");

    fireEvent.click(screen.getByTestId("terraform-subtab-settings"));
    fireEvent.change(screen.getByTestId("tf-setting-region"), { target: { value: "ap-southeast-1" } });
    fireEvent.change(screen.getByTestId("tf-setting-project"), { target: { value: "orders-prod" } });
    fireEvent.click(screen.getByTestId("tf-setting-default-tags"));
    fireEvent.click(screen.getByTestId("terraform-settings-apply-btn"));

    await waitFor(() => {
      expect(api.getTerraformBundle).toHaveBeenLastCalledWith("doc_tf_v2", expect.objectContaining({
        region: "ap-southeast-1",
        project_name: "orders-prod",
        include_default_tags: true
      }));
    });
    expect(screen.getByText(/Customized/)).toBeTruthy();

    fireEvent.click(screen.getByTestId("terraform-settings-reset-btn"));
    await waitFor(() => {
      expect(api.getTerraformBundle).toHaveBeenLastCalledWith("doc_tf_v2");
    });
  });

  it("Validate HCL runs offline validation and shows clickable diagnostics", async () => {
    const api = makeApi();
    render(<TerraformWorkbenchView api={api} docId="doc_tf_v2" document={makeDoc()} />);
    await screen.findByText("Terraform HCL Baseline");
    fireEvent.click(screen.getByTestId("terraform-validate-hcl-btn"));
    await waitFor(() => {
      expect(screen.getByTestId("terraform-validation-panel")).toBeTruthy();
    });
    expect(screen.getByText(/Check bucket naming/)).toBeTruthy();
    fireEvent.click(screen.getByText(/main\.tf:2/));
    expect(screen.getByTestId("terraform-subtab-code").getAttribute("aria-selected")).toBe("true");
  });

  it("AI Enhance panel runs enhancement, shows Rust HCL validation, toggles AI vs baseline, and discards cleanly", async () => {
    const api = makeApi();
    render(<TerraformWorkbenchView api={api} docId="doc_tf_v2" document={makeDoc()} />);
    await screen.findByText("Terraform HCL Baseline");

    fireEvent.click(screen.getByTestId("terraform-ai-enhance-btn"));
    expect(screen.getByTestId("terraform-ai-enhance-panel")).toBeTruthy();
    fireEvent.click(screen.getByTestId("terraform-ai-run-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("terraform-ai-enhance-result")).toBeTruthy();
    });
    expect(screen.getByTestId("terraform-ai-summary").textContent).toContain("Hardened S3 bucket");
    expect(screen.getByTestId("terraform-ai-hcl-status").textContent).toContain("PASS");
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("AI enhanced hardening"));

    fireEvent.click(screen.getByTestId("terraform-ai-view-baseline"));
    await waitFor(() => expect(document.querySelector("pre")?.textContent).not.toContain("AI enhanced hardening"));

    fireEvent.click(screen.getByTestId("terraform-ai-view-enhanced"));
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("AI enhanced hardening"));

    fireEvent.click(screen.getByTestId("terraform-ai-view-diff"));
    await waitFor(() => {
      expect(screen.getByTestId("terraform-diff-view")).toBeTruthy();
      expect(document.querySelector(".p2a-ide-line-add")).toBeTruthy();
    });

    fireEvent.click(screen.getByTestId("terraform-ai-discard-btn"));
    expect(screen.queryByTestId("terraform-ai-enhance-result")).toBeNull();
    await waitFor(() => expect(document.querySelector("pre")?.textContent).not.toContain("AI enhanced hardening"));
  });

  it("forwards activePageId on multi-page docs and toggles All Pages (Modules) scope", async () => {
    const api = makeApi();
    const multiDoc: ArchitectureDocument = {
      ...makeDoc(),
      pages: [
        makeDoc().pages[0],
        {
          ...makeDoc().pages[0],
          id: "page_data",
          name: "Data Tier"
        }
      ]
    };
    const { rerender } = render(
      <TerraformWorkbenchView api={api} docId="doc_tf_v2" docRevision={3} activePageId="page_main" document={multiDoc} />
    );
    await screen.findByText("Terraform HCL Baseline");
    expect(api.getTerraformBundle).toHaveBeenLastCalledWith("doc_tf_v2", { pageId: "page_main" });

    rerender(
      <TerraformWorkbenchView api={api} docId="doc_tf_v2" docRevision={3} activePageId="page_data" document={multiDoc} />
    );
    await waitFor(() => {
      expect(api.getTerraformBundle).toHaveBeenLastCalledWith("doc_tf_v2", { pageId: "page_data" });
    });

    fireEvent.click(screen.getByTestId("iac-scope-all"));
    await waitFor(() => {
      expect(api.getTerraformBundle).toHaveBeenLastCalledWith("doc_tf_v2", { allPages: true });
    });
  });

  it("clears stale AI overlay when Settings are applied and resets settings when switching projects", async () => {
    const api = makeApi();
    const { rerender } = render(
      <TerraformWorkbenchView api={api} docId="doc_tf_v2" docRevision={3} document={makeDoc()} />
    );
    await screen.findByText("Terraform HCL Baseline");

    fireEvent.click(screen.getByTestId("terraform-ai-enhance-btn"));
    fireEvent.click(screen.getByTestId("terraform-ai-run-btn"));
    await waitFor(() => expect(screen.getByTestId("terraform-ai-enhance-result")).toBeTruthy());
    await waitFor(() => expect(document.querySelector("pre")?.textContent).toContain("AI enhanced hardening"));

    fireEvent.click(screen.getByTestId("terraform-subtab-settings"));
    fireEvent.change(screen.getByTestId("tf-setting-region"), { target: { value: "ap-southeast-1" } });
    fireEvent.click(screen.getByTestId("terraform-settings-apply-btn"));
    expect(screen.getByText(/Customized/)).toBeTruthy();

    // Switch to a different document -> custom settings must reset.
    const api2 = makeApi();
    rerender(
      <TerraformWorkbenchView api={api2} docId="doc_other" docRevision={1} document={makeDoc()} />
    );
    await waitFor(() => {
      expect(api2.getTerraformBundle).toHaveBeenLastCalledWith("doc_other");
    });
    expect(screen.queryByText(/Customized/)).toBeNull();
  });

  it("auto-opens HCL diagnostics after AI Enhance and jumps to exact line on click and resource click", async () => {
    const errorEnhancement: IacAiEnhanceResponse = {
      request_id: "enh_err",
      provider_id: "mock",
      model_id: "mock-semantic-v1",
      format: "terraform",
      files: makeBundle().files,
      changed_files: ["main.tf"],
      summary: "AI output had HCL error",
      highlights: [],
      hcl_validation: {
        valid: false,
        mode: "offline-static",
        files_hashes: {},
        block_count: 1,
        resource_addresses: [],
        diagnostics: [
          { code: "IAC_HCL_SYNTAX", severity: "error", file: "main.tf", line: 2, message: "Unclosed block" }
        ]
      },
      prompt_redactions: 0,
      output_redactions: 0,
      mode: "llm",
      requires_approval: true
    };
    const api = makeApi({
      enhanceIacWithAi: vi.fn(async () => errorEnhancement)
    });
    render(<TerraformWorkbenchView api={api} docId="doc_tf_v2" document={makeDoc()} />);
    await screen.findByText("Terraform HCL Baseline");

    fireEvent.click(screen.getByTestId("terraform-ai-enhance-btn"));
    fireEvent.click(screen.getByTestId("terraform-ai-run-btn"));

    await waitFor(() => {
      expect(screen.getByTestId("terraform-validation-panel")).toBeTruthy();
      expect(screen.getByText(/Unclosed block/)).toBeTruthy();
    });
    fireEvent.click(screen.getByText(/main\.tf:2/));
    await waitFor(() => {
      expect(document.querySelector(".p2a-ide-line-act")?.textContent).toContain("bucket");
    });

    // Resources tab opens exact resource line in code view
    fireEvent.click(screen.getByTestId("terraform-subtab-resources"));
    fireEvent.click(screen.getByTestId("terraform-resource-open-aws_s3_bucket.n_s3"));
    await waitFor(() => {
      expect(document.querySelector(".p2a-ide-line-act")?.textContent).toContain('resource "aws_s3_bucket" "n_s3"');
    });
  });
});
