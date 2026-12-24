import { MAX_IMPORT_BYTES } from "../../api/limits";
import type { DocumentApiPort, DriftSyncApiPort } from "../../api/client";
import type { ArchitectureDocument, DocumentSummary, WorkbenchTab } from "../../api/types";
import type { IacImportPreviewState } from "../canvasStateTypes";
import { classifyImportFile } from "./importClassifier";

export interface ImportWorkflowContext {
  api: DocumentApiPort & Pick<DriftSyncApiPort, "importIacPreview">;
  documents: DocumentSummary[];
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  showInfo: (msg: string) => void;
  setIacImportPreview: (state: IacImportPreviewState | null) => void;
  activeDoc?: ArchitectureDocument | null;
  activeRevision?: number;
  isExampleId?: (id: string) => boolean;
}

interface BlankTarget {
  id: string;
  title: string;
  revision: number;
}

function toSafeSourceId(filename: string): string {
  return filename.replace(/\.[^.]+$/, "").replace(/[^a-zA-Z0-9_-]/g, "_") || "iac_import";
}

/** Returns `baseId` when free, otherwise a suffixed id that is not used by any existing document. */
export function resolveUniqueDocId(baseId: string, documents: readonly DocumentSummary[]): string {
  if (!documents.some((d) => d.id === baseId)) return baseId;
  const stamp = Date.now().toString(36);
  let candidate = `${baseId}_${stamp}`;
  let idx = 2;
  while (documents.some((d) => d.id === candidate)) {
    candidate = `${baseId}_${stamp}_${idx}`;
    idx += 1;
  }
  return candidate;
}

/**
 * Detects the user's active personal project when it is still empty (single page, no nodes,
 * edges, annotations, and at most the starter `aws_cloud` shell). Built-in examples are excluded.
 */
export function resolveBlankTarget(ctx: ImportWorkflowContext): BlankTarget | null {
  const doc = ctx.activeDoc;
  if (!doc || ctx.isExampleId?.(doc.meta.id) || doc.pages.length !== 1) return null;
  const topo = doc.pages[0]?.topology;
  if (!topo) return null;
  const containers = topo.containers ?? [];
  const emptyShell = containers.length === 0 || (containers.length === 1 && containers[0]?.id === "aws_cloud");
  if (!emptyShell || (topo.nodes?.length ?? 0) > 0 || (topo.edges?.length ?? 0) > 0 || (topo.annotations?.length ?? 0) > 0) {
    return null;
  }
  return { id: doc.meta.id, title: doc.meta.title, revision: ctx.activeRevision ?? doc.document_revision };
}

function withUserProjectTags(doc: ArchitectureDocument): ArchitectureDocument {
  const tags = (doc.meta.tags ?? []).filter((t) => t !== "p2a-example" && !t.startsWith("sample:"));
  if (!tags.includes("user-project")) tags.push("user-project");
  return { ...doc, meta: { ...doc.meta, tags } };
}

async function saveImportedDocument(
  doc: ArchitectureDocument,
  summary: string,
  ctx: ImportWorkflowContext,
  blank: BlankTarget | null
) {
  const persistentDoc = withUserProjectTags(doc);
  if (blank) {
    return ctx.api.saveDocument(
      { ...persistentDoc, meta: { ...persistentDoc.meta, id: blank.id, title: blank.title } },
      blank.revision,
      summary,
      { approveDestructive: true }
    );
  }
  const id = resolveUniqueDocId(persistentDoc.meta.id, ctx.documents);
  const target = id === persistentDoc.meta.id ? persistentDoc : { ...persistentDoc, meta: { ...persistentDoc.meta, id } };
  return ctx.api.saveDocument(target, null, summary);
}

async function importCanonicalP2a(filename: string, content: string, fmt: "yaml" | "json", ctx: ImportWorkflowContext) {
  const blank = resolveBlankTarget(ctx);
  if (blank) {
    const res = await ctx.api.importYaml(content, { format: fmt, save: false });
    const saved = await saveImportedDocument(res.document, `Imported ${filename}`, ctx, blank);
    await ctx.refreshAll(saved.document.id);
    ctx.showInfo(`Imported "${filename}" into "${saved.document.title}" and validated with Rust schema + AWS rules.`);
    ctx.onSwitchTab("canvas");
    return;
  }
  const res = await ctx.api.importYaml(content, { format: fmt, save: true });
  await ctx.refreshAll(res.summary?.id ?? res.document.meta.id);
  ctx.showInfo(`Imported "${filename}" and validated with Rust schema + AWS rules.`);
  ctx.onSwitchTab("canvas");
}

export async function runFileImportWorkflow(file: File, ctx: ImportWorkflowContext): Promise<void> {
  if (file.size > MAX_IMPORT_BYTES) {
    throw new Error(`Import file "${file.name}" exceeds the 2 MiB size limit.`);
  }
  const text = await file.text();
  const classified = classifyImportFile(file.name, text);
  const safeSourceId = toSafeSourceId(file.name);

  if (classified.kind === "unsupported") {
    throw new Error(classified.reason ?? `Unsupported import file "${file.name}".`);
  }
  if (classified.kind === "drawio") {
    const blank = resolveBlankTarget(ctx);
    const documentId = blank?.id ?? resolveUniqueDocId(safeSourceId, ctx.documents);
    const preview = await ctx.api.importDrawio(text, { documentId });
    const saved = await saveImportedDocument(preview.document, `Imported ${file.name} (${preview.fidelity})`, ctx, blank);
    await ctx.refreshAll(saved.document.id);
    ctx.showInfo(
      `Imported Draw.io "${file.name}"${blank ? ` into "${saved.document.title}"` : ""} (${preview.fidelity}, ${preview.warnings.length} warning(s)).`
    );
    ctx.onSwitchTab("canvas");
    return;
  }
  if (classified.kind === "mermaid") {
    const blank = resolveBlankTarget(ctx);
    const documentId = blank?.id ?? resolveUniqueDocId(safeSourceId, ctx.documents);
    const preview = await ctx.api.importMermaid(text, { documentId });
    const saved = await saveImportedDocument(preview.document, `Imported Mermaid ${file.name}`, ctx, blank);
    await ctx.refreshAll(saved.document.id);
    ctx.showInfo(
      `Imported Mermaid "${file.name}"${blank ? ` into "${saved.document.title}"` : ""} (${preview.summary.nodes_mapped} nodes, ${preview.summary.edges_mapped} edges, ${preview.warnings.length} warning(s)).`
    );
    ctx.onSwitchTab("canvas");
    return;
  }
  if (classified.kind === "p2a_canonical") {
    return importCanonicalP2a(file.name, text, classified.canonicalFormat ?? (file.name.toLowerCase().endsWith(".json") ? "json" : "yaml"), ctx);
  }
  if (classified.kind === "ambiguous") {
    ctx.setIacImportPreview({
      filename: file.name,
      content: text,
      kind: "ambiguous",
      candidates: classified.candidates,
      reason: classified.reason
    });
    return;
  }

  const response = await ctx.api.importIacPreview({
    source_kind: classified.kind,
    source_id: safeSourceId,
    content: text
  });
  ctx.setIacImportPreview({
    filename: file.name,
    content: text,
    kind: classified.kind,
    response
  });
}

export async function selectIacImportKindWorkflow(
  current: IacImportPreviewState,
  kind: string,
  ctx: ImportWorkflowContext
): Promise<void> {
  if (kind === "p2a_canonical") {
    ctx.setIacImportPreview(null);
    return importCanonicalP2a(current.filename, current.content, current.filename.toLowerCase().endsWith(".json") ? "json" : "yaml", ctx);
  }
  const response = await ctx.api.importIacPreview({
    source_kind: kind,
    source_id: toSafeSourceId(current.filename),
    content: current.content
  });
  ctx.setIacImportPreview({
    ...current,
    kind: kind as "terraform" | "terraform_json" | "cloudformation",
    response
  });
}

export async function approveIacImportWorkflow(
  current: IacImportPreviewState,
  ctx: ImportWorkflowContext
): Promise<void> {
  if (!current.response) return;
  const blank = resolveBlankTarget(ctx);
  const saved = await saveImportedDocument(
    current.response.preview.document,
    `Import IaC (${current.response.preview.source_kind}) from ${current.filename}`,
    ctx,
    blank
  );
  ctx.setIacImportPreview(null);
  await ctx.refreshAll(saved.document.id);
  ctx.onSwitchTab("canvas");
  ctx.showInfo(
    `Imported IaC canvas "${saved.document.title}" (rev ${saved.document.document_revision}).`
  );
}
