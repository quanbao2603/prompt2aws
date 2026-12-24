import { describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument, DocumentSummary } from "../../api/types";
import { resolveBlankTarget, resolveUniqueDocId, runFileImportWorkflow, approveIacImportWorkflow, type ImportWorkflowContext } from "./iacImportWorkflow";

const EMPTY_DOC = {
  schema_version: 1,
  spec_revision: "1.2",
  meta: { id: "demo", title: "Demo", default_region: "us-east-1", tags: [] },
  document_revision: 1,
  pages: [
    {
      id: "page_main",
      name: "Architecture",
      direction: "LR",
      profiles: ["aws"],
      topology: {
        containers: [{ id: "aws_cloud", kind: "aws_cloud", label: "AWS Cloud" }],
        nodes: [],
        edges: [],
        annotations: []
      }
    }
  ]
} as unknown as ArchitectureDocument;

const IMPORTED = {
  ...EMPTY_DOC,
  meta: { id: "my_aws_architecture", title: "Imported", default_region: "us-east-1", tags: [] },
  pages: [{ ...EMPTY_DOC.pages[0]!, topology: { containers: [], nodes: [{ id: "n1" }], edges: [], annotations: [] } }]
} as unknown as ArchitectureDocument;

const SUMMARY = (id: string, title = id): DocumentSummary =>
  ({ id, title, document_revision: 1, topology_fingerprint: "t", full_fingerprint: "f" }) as unknown as DocumentSummary;

function makeCtx(overrides: Partial<ImportWorkflowContext> = {}) {
  const saveDocument = vi.fn().mockResolvedValue({ document: SUMMARY("demo", "Demo"), version: {} });
  const importYaml = vi.fn().mockResolvedValue({ document: IMPORTED, summary: null, migration: {}, validation: {}, version: null });
  const importDrawio = vi.fn().mockResolvedValue({ document: IMPORTED, fidelity: "high", warnings: [] });
  const ctx: ImportWorkflowContext = {
    api: { saveDocument, importYaml, importDrawio, importIacPreview: vi.fn() } as unknown as ImportWorkflowContext["api"],
    documents: [],
    refreshAll: vi.fn().mockResolvedValue(undefined),
    onSwitchTab: vi.fn(),
    showInfo: vi.fn(),
    setIacImportPreview: vi.fn(),
    ...overrides
  };
  return { ctx, saveDocument, importYaml, importDrawio };
}

describe("resolveUniqueDocId", () => {
  it("returns the base id when free and suffixes it on collision", () => {
    expect(resolveUniqueDocId("x", [])).toBe("x");
    const suffixed = resolveUniqueDocId("my_aws_architecture", [SUMMARY("my_aws_architecture")]);
    expect(suffixed.startsWith("my_aws_architecture_")).toBe(true);
    expect(suffixed).not.toBe("my_aws_architecture");
  });
});

describe("resolveBlankTarget", () => {
  it("accepts an empty personal project and rejects Home, examples, and non-empty projects", () => {
    expect(resolveBlankTarget(makeCtx({ activeDoc: EMPTY_DOC, activeRevision: 1 }).ctx)).toEqual({ id: "demo", title: "Demo", revision: 1 });
    expect(resolveBlankTarget(makeCtx({ activeDoc: null }).ctx)).toBeNull();
    expect(resolveBlankTarget(makeCtx({ activeDoc: EMPTY_DOC, isExampleId: () => true }).ctx)).toBeNull();
    expect(resolveBlankTarget(makeCtx({ activeDoc: IMPORTED }).ctx)).toBeNull();
  });
});

describe("import workflow targeting", () => {
  it("Draw.io re-import deduplicates the document id instead of colliding (no PORT_CONFLICT)", async () => {
    const { ctx, saveDocument, importDrawio } = makeCtx({ documents: [SUMMARY("my_aws_architecture")] });
    const file = new File(["<mxfile/>"], "my_aws_architecture.drawio", { type: "application/xml" });
    Object.defineProperty(file, "text", { value: async () => "<mxfile><diagram/></mxfile>" });
    await runFileImportWorkflow(file, ctx);
    expect(importDrawio.mock.calls[0]?.[1]?.documentId).not.toBe("my_aws_architecture");
    expect(saveDocument.mock.calls[0]?.[1]).toBeNull();
    expect(String(saveDocument.mock.calls[0]?.[0]?.meta?.id)).toMatch(/^my_aws_architecture_/);
  });

  it("Draw.io import into an empty personal project saves directly into that project", async () => {
    const { ctx, saveDocument, importDrawio } = makeCtx({ activeDoc: EMPTY_DOC, activeRevision: 1 });
    const file = new File(["<mxfile/>"], "arch.drawio", { type: "application/xml" });
    Object.defineProperty(file, "text", { value: async () => "<mxfile><diagram/></mxfile>" });
    await runFileImportWorkflow(file, ctx);
    expect(importDrawio.mock.calls[0]?.[1]?.documentId).toBe("demo");
    expect(saveDocument).toHaveBeenCalledWith(expect.objectContaining({ meta: expect.objectContaining({ id: "demo", title: "Demo" }) }), 1, expect.any(String), { approveDestructive: true });
  });

  it("canonical .p2a.yaml import into an empty personal project validates without saving, then saves into it", async () => {
    const { ctx, saveDocument, importYaml } = makeCtx({ activeDoc: EMPTY_DOC, activeRevision: 1 });
    const file = new File(["schema_version: 1\n"], "arch.p2a.yaml", { type: "application/yaml" });
    Object.defineProperty(file, "text", { value: async () => "schema_version: 1\npages:\n  - id: page_main\n" });
    await runFileImportWorkflow(file, ctx);
    expect(importYaml).toHaveBeenCalledWith(expect.any(String), { format: "yaml", save: false });
    expect(saveDocument).toHaveBeenCalledWith(expect.objectContaining({ meta: expect.objectContaining({ id: "demo" }) }), 1, expect.any(String), { approveDestructive: true });
  });

  it("canonical import on Home, on a non-empty project, or a built-in example creates a new project via save: true", async () => {
    for (const overrides of [{ activeDoc: null }, { activeDoc: IMPORTED }, { activeDoc: EMPTY_DOC, isExampleId: () => true }]) {
      const { ctx, saveDocument, importYaml } = makeCtx(overrides);
      const file = new File(["x"], "arch.p2a.yaml", { type: "application/yaml" });
      Object.defineProperty(file, "text", { value: async () => "schema_version: 1\npages:\n  - id: page_main\n" });
      await runFileImportWorkflow(file, ctx);
      expect(importYaml).toHaveBeenCalledWith(expect.any(String), { format: "yaml", save: true });
      expect(saveDocument).not.toHaveBeenCalled();
    }
  });

  it("strips built-in example tags and marks imported documents as persistent user-project", async () => {
    const exportedTemplate = {
      ...IMPORTED,
      meta: { ...IMPORTED.meta, tags: ["aws", "p2a-example", "sample:ha_three_tier"] }
    } as unknown as ArchitectureDocument;
    const { ctx, saveDocument, importYaml } = makeCtx({ activeDoc: EMPTY_DOC, activeRevision: 1 });
    importYaml.mockResolvedValue({ document: exportedTemplate, summary: null, migration: {}, validation: {}, version: null });
    const file = new File(["schema_version: 1\n"], "arch.p2a.yaml", { type: "application/yaml" });
    Object.defineProperty(file, "text", { value: async () => "schema_version: 1\npages:\n  - id: page_main\n" });
    await runFileImportWorkflow(file, ctx);
    const savedDoc = saveDocument.mock.calls[0]?.[0];
    expect(savedDoc?.meta?.tags).toEqual(["aws", "user-project"]);
  });

  it("Terraform approval into an empty personal project saves into that project", async () => {
    const { ctx, saveDocument } = makeCtx({ activeDoc: EMPTY_DOC, activeRevision: 1 });
    await approveIacImportWorkflow(
      {
        filename: "main.tf",
        content: "",
        kind: "terraform",
        response: { preview: { source_kind: "terraform", document: IMPORTED } }
      } as never,
      ctx
    );
    expect(saveDocument).toHaveBeenCalledWith(expect.objectContaining({ meta: expect.objectContaining({ id: "demo" }) }), 1, expect.any(String), { approveDestructive: true });
  });
});
