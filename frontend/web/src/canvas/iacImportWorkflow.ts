import type { LocalCanvasApiPort } from "../api/client";
import type { DocumentSummary, WorkbenchTab } from "../api/types";
import type { IacImportPreviewState } from "../components/IacImportPreviewModal";
import { classifyImportFile, MAX_IMPORT_BYTES } from "./importClassifier";

export interface ImportWorkflowContext {
  api: LocalCanvasApiPort;
  documents: DocumentSummary[];
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  showInfo: (msg: string) => void;
  setIacImportPreview: (state: IacImportPreviewState | null) => void;
}

function toSafeSourceId(filename: string): string {
  return filename.replace(/\.[^.]+$/, "").replace(/[^a-zA-Z0-9_-]/g, "_") || "iac_import";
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
    const preview = await ctx.api.importDrawio(text, { documentId: safeSourceId });
    const saved = await ctx.api.saveDocument(
      preview.document,
      null,
      `Imported ${file.name} (${preview.fidelity})`
    );
    await ctx.refreshAll(saved.document.id);
    ctx.showInfo(
      `Imported Draw.io "${file.name}" (${preview.fidelity}, ${preview.warnings.length} warning(s)).`
    );
    ctx.onSwitchTab("canvas");
    return;
  }
  if (classified.kind === "p2a_canonical") {
    const fmt =
      classified.canonicalFormat ?? (file.name.toLowerCase().endsWith(".json") ? "json" : "yaml");
    const res = await ctx.api.importYaml(text, { format: fmt, save: true });
    await ctx.refreshAll(res.summary?.id ?? res.document.meta.id);
    ctx.showInfo(`Imported "${file.name}" and validated with Rust schema + AWS rules.`);
    ctx.onSwitchTab("canvas");
    return;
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
    const fmt = current.filename.toLowerCase().endsWith(".json") ? "json" : "yaml";
    const res = await ctx.api.importYaml(current.content, { format: fmt, save: true });
    ctx.setIacImportPreview(null);
    await ctx.refreshAll(res.summary?.id ?? res.document.meta.id);
    ctx.onSwitchTab("canvas");
    ctx.showInfo(`Imported "${current.filename}" and validated with Rust schema + AWS rules.`);
    return;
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
  const previewDoc = current.response.preview.document;
  const collides = ctx.documents.some((d) => d.id === previewDoc.meta.id);
  const docToSave = collides
    ? {
        ...previewDoc,
        meta: { ...previewDoc.meta, id: `${previewDoc.meta.id}_${Date.now().toString(36)}` }
      }
    : previewDoc;
  const saved = await ctx.api.saveDocument(
    docToSave,
    null,
    `Import IaC (${current.response.preview.source_kind}) from ${current.filename}`
  );
  ctx.setIacImportPreview(null);
  await ctx.refreshAll(saved.document.id);
  ctx.onSwitchTab("canvas");
  ctx.showInfo(
    `Imported IaC canvas "${saved.document.title}" (rev ${saved.document.document_revision}).`
  );
}
