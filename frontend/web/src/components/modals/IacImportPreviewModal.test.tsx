import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useRef, useState } from "react";

import { createLocalCanvasApiClient, type LocalCanvasApiPort } from "../../api/client";
import type { ArchitectureDocument, DocumentSummary, LayoutResult } from "../../api/types";
import { ExportMenu } from "../toolbar/ExportMenu";
import { IacImportPreviewModal } from "./IacImportPreviewModal";
import { useDocumentLifecycleActions } from "../../hooks/document/useDocumentLifecycleActions";
import type { LatestDocSnapshot } from "../../hooks/document/useWorkspaceDocs";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

const IMPORTED_DOC: ArchitectureDocument = {
  schema_version: 2,
  document_revision: 1,
  meta: { id: "iac_main_tf", title: "Imported Terraform VPC" },
  pages: [
    {
      id: "page_main",
      name: "Main",
      topology: {
        containers: [{ id: "vpc_1", kind: "vpc", label: "VPC" }],
        nodes: [{ id: "alb_1", kind: "aws_service", label: "ALB", parent: "vpc_1" }],
        edges: []
      }
    }
  ]
};

const EMPTY_LAYOUT: LayoutResult = {
  page_id: "page_main",
  bounds: { x: 0, y: 0, w: 400, h: 300 },
  topology_fingerprint: "sha256:t1",
  full_fingerprint: "sha256:f1",
  containers: {},
  nodes: {},
  edges: {}
};

function makeStubApi(
  importIacPreview: LocalCanvasApiPort["importIacPreview"],
  saveDocument: LocalCanvasApiPort["saveDocument"]
): LocalCanvasApiPort {
  const client = createLocalCanvasApiClient({
    json: { requestJson: vi.fn().mockRejectedValue(new Error("Unexpected call")) },
    events: { subscribeEvents: vi.fn(() => () => undefined) }
  });
  client.importIacPreview = importIacPreview;
  client.saveDocument = saveDocument;
  return client;
}

function LifecycleHarness({
  api,
  onInfo,
  onError
}: {
  api: LocalCanvasApiPort;
  onInfo: (m: string) => void;
  onError: (e: unknown) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [docs, setDocs] = useState<DocumentSummary[]>([
    {
      id: "active_doc",
      title: "Active Doc",
      document_revision: 3,
      topology_fingerprint: "sha256:active",
      full_fingerprint: "sha256:active_full"
    }
  ]);
  const latestDocRef = useRef<LatestDocSnapshot>({
    docId: "active_doc",
    revision: 3,
    topoFp: "sha256:active",
    fullFp: "sha256:active_full",
    pageId: "page_main",
    doc: null,
    layout: EMPTY_LAYOUT
  });

  const actions = useDocumentLifecycleActions({
    api,
    resolvedTheme: "light",
    activeDocId: "active_doc",
    documents: docs,
    latestDocRef,
    enqueueWrite: (task) => task(),
    commitDocState: () => undefined,
    setDocuments: setDocs,
    loadDocument: async () => undefined,
    refreshDocLists: async () => undefined,
    refreshAll: async () => undefined,
    onSwitchTab: () => undefined,
    isExampleId: () => false,
    runBusy: async (fn) => {
      setBusy(true);
      try {
        await fn();
      } catch (err) {
        onError(err);
      } finally {
        setBusy(false);
      }
    },
    showInfo: onInfo
  });

  return (
    <div>
      <input
        type="file"
        data-testid="test-file-input"
        onChange={(e) => {
          const f = e.target.files?.[0];
          if (f) void actions.handleFileImport(f);
        }}
      />
      <IacImportPreviewModal
        state={actions.iacImportPreview}
        busy={busy}
        onSelectKind={(k) => void actions.handleSelectIacImportKind(k)}
        onApprove={() => void actions.handleApproveIacImport()}
        onClose={actions.closeIacImportPreview}
      />
    </div>
  );
}

describe("WLP-4 IacImportPreviewModal, Lifecycle & ExportMenu", () => {
  it("opens preview modal on .tf upload without auto-commit, shows diagnostics, and creates new canvas on Approve", async () => {
    const importIacPreview = vi.fn().mockResolvedValue({
      api_version: "v1",
      requires_approval: true,
      preview: {
        source_kind: "terraform",
        source_id: "main",
        document: IMPORTED_DOC,
        mapped_count: 1,
        unmapped_resources: [{ address: "aws_null.x", resource_type: "aws_null", raw_summary: "unsupported" }],
        warnings: [{ code: "W_SKIP", message: "Skipped unsupported resource" }]
      },
      page_layouts: [],
      layout_unavailable_reason: "Validation blocked auto-layout for orphan node"
    });
    const saveDocument = vi.fn().mockResolvedValue({
      document: {
        id: "iac_main_tf",
        title: "Imported Terraform VPC",
        document_revision: 1,
        topology_fingerprint: "sha256:t1",
        full_fingerprint: "sha256:f1"
      },
      version: {
        version_id: "v1",
        document_revision: 1,
        actor: "web-user",
        summary: "Import IaC",
        created_at_epoch_secs: 1700000000
      }
    });
    const onInfo = vi.fn();
    const onError = vi.fn();
    const api = makeStubApi(importIacPreview, saveDocument);

    render(<LifecycleHarness api={api} onInfo={onInfo} onError={onError} />);

    const tfFile = new File(['resource "aws_vpc" "vpc_1" {}'], "main.tf", { type: "text/plain" });
    Object.defineProperty(tfFile, "text", {
      value: async () => 'resource "aws_vpc" "vpc_1" {}'
    });
    fireEvent.change(screen.getByTestId("test-file-input"), { target: { files: [tfFile] } });

    const modal = await screen.findByTestId("iac-import-preview-modal");
    expect(modal.textContent).toContain("1 mapped resource(s)");
    expect(modal.textContent).toContain("aws_null.x");
    expect(modal.textContent).toContain("Skipped unsupported resource");
    expect(screen.getByTestId("iac-layout-unavailable").textContent).toContain(
      "Validation blocked auto-layout for orphan node"
    );
    expect(saveDocument).not.toHaveBeenCalled();

    fireEvent.click(screen.getByTestId("iac-import-approve-btn"));
    await waitFor(() =>
      expect(saveDocument).toHaveBeenCalledWith(
        { ...IMPORTED_DOC, meta: { ...IMPORTED_DOC.meta, tags: ["user-project"] } },
        null,
        "Import IaC (terraform) from main.tf"
      )
    );
    await waitFor(() => expect(screen.queryByTestId("iac-import-preview-modal")).toBeNull());
    expect(onInfo).toHaveBeenCalledWith(expect.stringContaining("Imported Terraform VPC"));
    expect(onError).not.toHaveBeenCalled();
  });

  it("prompts user when file classification is ambiguous and previews selected IaC format", async () => {
    const importIacPreview = vi.fn().mockResolvedValue({
      api_version: "v1",
      requires_approval: true,
      preview: {
        source_kind: "cloudformation",
        document: IMPORTED_DOC,
        mapped_count: 1,
        warnings: []
      },
      page_layouts: [EMPTY_LAYOUT]
    });
    const api = makeStubApi(importIacPreview, vi.fn());

    render(<LifecycleHarness api={api} onInfo={vi.fn()} onError={vi.fn()} />);

    const ambFile = new File(['{"custom":"data"}'], "ambiguous.json", { type: "application/json" });
    Object.defineProperty(ambFile, "text", { value: async () => '{"custom":"data"}' });
    fireEvent.change(screen.getByTestId("test-file-input"), { target: { files: [ambFile] } });

    const modal = await screen.findByTestId("iac-import-preview-modal");
    expect(modal.textContent).toContain("Select Format");
    expect(importIacPreview).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "AWS CloudFormation / CDK" }));
    await waitFor(() =>
      expect(importIacPreview).toHaveBeenCalledWith({
        source_kind: "cloudformation",
        source_id: "ambiguous",
        content: '{"custom":"data"}'
      })
    );
  });

  it("renders grouped ExportMenu items and exposes ZIP bundles only when pageCount > 1", async () => {
    const onExport = vi.fn();
    const onExportBundle = vi.fn();

    const { rerender } = render(
      <ExportMenu
        disabled={false}
        open={true}
        pageCount={1}
        onToggle={vi.fn()}
        onClose={vi.fn()}
        onExport={onExport}
        onExportBundle={onExportBundle}
      />
    );

    expect(await screen.findByText("Current Page")).toBeTruthy();
    expect(screen.getByText("Project & All Pages")).toBeTruthy();
    expect(screen.getByText("Canonical YAML (.p2a.yaml)")).toBeTruthy();
    expect(screen.getByText("Canonical JSON (.p2a.json)")).toBeTruthy();
    expect(screen.getByText("Draw.io (All Pages)")).toBeTruthy();
    expect(screen.queryByText("SVG Bundle (ZIP)")).toBeNull();

    fireEvent.click(screen.getByText("Canonical YAML (.p2a.yaml)"));
    expect(onExport).toHaveBeenCalledWith("yaml");

    rerender(
      <ExportMenu
        disabled={false}
        open={true}
        pageCount={3}
        onToggle={vi.fn()}
        onClose={vi.fn()}
        onExport={onExport}
        onExportBundle={onExportBundle}
      />
    );
    expect(screen.getByText("SVG Bundle (ZIP)")).toBeTruthy();
    expect(screen.getByText("PNG Bundle (ZIP)")).toBeTruthy();

    fireEvent.click(screen.getByText("SVG Bundle (ZIP)"));
    expect(onExportBundle).toHaveBeenCalledWith("svg_zip", undefined);
  });

  it("rejects oversized > 2 MiB file cleanly before API call and prompts on ambiguous .yaml", async () => {
    const importIacPreview = vi.fn();
    const saveDocument = vi.fn();
    const onError = vi.fn();
    const api = makeStubApi(importIacPreview, saveDocument);

    render(<LifecycleHarness api={api} onInfo={vi.fn()} onError={onError} />);

    // 1. Oversized (> 2 MiB) file is rejected cleanly without invoking backend APIs.
    const hugeFile = new File(["x"], "huge.tf", { type: "text/plain" });
    Object.defineProperty(hugeFile, "size", { value: 2 * 1024 * 1024 + 1 });
    fireEvent.change(screen.getByTestId("test-file-input"), { target: { files: [hugeFile] } });

    await waitFor(() => expect(onError).toHaveBeenCalledTimes(1));
    expect(String(onError.mock.calls[0]?.[0])).toContain("2 MiB size limit");
    expect(importIacPreview).not.toHaveBeenCalled();
    expect(saveDocument).not.toHaveBeenCalled();

    // 2. Ambiguous .yaml opens user format picker with CloudFormation & Canonical p2a choices.
    const ambYaml = new File(["name: custom\nitems:\n  - a\n"], "ambiguous.yaml", {
      type: "application/yaml"
    });
    Object.defineProperty(ambYaml, "text", { value: async () => "name: custom\nitems:\n  - a\n" });
    fireEvent.change(screen.getByTestId("test-file-input"), { target: { files: [ambYaml] } });

    const modal = await screen.findByTestId("iac-import-preview-modal");
    expect(modal.textContent).toContain("Select Format");
    expect(screen.getByRole("button", { name: "AWS CloudFormation / CDK" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Canonical prompt2aws (YAML / JSON)" })).toBeTruthy();
    expect(importIacPreview).not.toHaveBeenCalled();
  });
});
