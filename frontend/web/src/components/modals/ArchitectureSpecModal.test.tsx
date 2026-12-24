import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ArchitectureSpecModal } from "./ArchitectureSpecModal";
import { MermaidImportModal } from "./MermaidImportModal";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("ArchitectureSpecModal", () => {
  it("auto-loads offline spec and switches between preview/raw and AI mode", async () => {
    const generate = vi.fn(async (_docId: string, opts?: { mode?: string }) => ({
      api_version: "v1",
      document_id: "doc_1",
      spec: {
        document_id: "doc_1",
        document_title: opts?.mode === "ai" ? "AI Enhanced Doc" : "My Arch",
        mode: opts?.mode ?? "offline",
        markdown:
          opts?.mode === "ai"
            ? "# AI Spec\n\nEnhanced summary."
            : "# Offline Spec\n\n## 2. Topology\n\n**Page `page_main` (Architecture):**\n\n| Node | Kind |\n|---|---|\n| `api` | service |\n\n- [x] Checked\n- Unchecked",
        page_count: 1,
        node_count: 3,
        edge_count: 2,
        estimated_monthly_usd: 42.5,
        open_findings_count: 1,
        model_used: opts?.mode === "ai" ? "gpt-test" : null
      }
    }));

    render(
      <ArchitectureSpecModal
        open
        api={{ generateArchitectureSpec: generate }}
        docId="doc_1"
        docTitle="My Arch"
        pageId="page_main"
        onClose={vi.fn()}
      />
    );

    await waitFor(() => expect(screen.getByTestId("spec-view-raw")).toBeTruthy());
    await waitFor(() => expect(screen.getByText("Offline Spec")).toBeTruthy());
    expect(screen.getByText("$42.50 / mo est.")).toBeTruthy();
    // Bold text containing inline code must render nested <code> without literal backticks
    expect(screen.getByText("page_main").tagName).toBe("CODE");
    expect(screen.getByTestId("architecture-spec-modal").textContent).not.toContain("**Page");

    fireEvent.click(screen.getByTestId("spec-view-raw"));
    expect(screen.getByTestId("spec-raw-markdown").textContent).toContain("# Offline Spec");

    fireEvent.click(screen.getByTestId("spec-mode-ai"));
    await waitFor(() => expect(generate).toHaveBeenCalledWith("doc_1", { mode: "ai", pageId: "page_main" }));
    fireEvent.click(screen.getByTestId("spec-view-preview"));
    await waitFor(() => expect(screen.getByText("Enhanced summary.")).toBeTruthy());
  });
});

describe("MermaidImportModal", () => {
  it("previews mermaid and commits into a new document", async () => {
    const importMermaid = vi.fn(async () => ({
      api_version: "v1",
      requires_approval: true,
      fidelity: "lossy",
      summary: {
        containers_mapped: 1,
        nodes_mapped: 3,
        edges_mapped: 2,
        annotations_mapped: 0,
        opaque_cells_preserved: 0,
        opaque_pages_preserved: 0,
        cells_skipped: 0
      },
      warnings: [],
      validation: { issues: [], summary: { error_count: 0, warning_count: 0, info_count: 0 } },
      document: {
        schema_version: 1,
        spec_revision: "1.2",
        document_revision: 0,
        meta: { id: "imported-mermaid", title: "Mermaid Import", tags: [] },
        pages: [
          {
            id: "page_main",
            name: "Mermaid Import",
            direction: "LR",
            profiles: ["aws"],
            topology: { containers: [], nodes: [], edges: [], annotations: [] }
          }
        ]
      }
    }));
    const saveDocument = vi.fn(async (doc: { meta: { id: string; title: string } }) => ({
      document: { id: doc.meta.id, title: doc.meta.title, document_revision: 1 },
      version: { version_id: "v1", document_revision: 1 }
    }));
    const onSaved = vi.fn(async () => undefined);
    const onNotice = vi.fn();

    render(
      <MermaidImportModal
        open
        api={{ importMermaid: importMermaid as never, saveDocument: saveDocument as never }}
        hasDocWithId={() => false}
        onSaved={onSaved}
        onNotice={onNotice}
        onError={vi.fn()}
        onClose={vi.fn()}
      />
    );

    fireEvent.click(screen.getByTestId("mermaid-preview-btn"));
    await waitFor(() => expect((screen.getByTestId("mermaid-commit-btn") as HTMLButtonElement).disabled).toBe(false));
    fireEvent.click(screen.getByTestId("mermaid-commit-btn"));

    await waitFor(() => expect(saveDocument).toHaveBeenCalledTimes(1));
    expect(onSaved).toHaveBeenCalledWith("imported-mermaid");
    expect(onNotice).toHaveBeenCalled();
  });
});
