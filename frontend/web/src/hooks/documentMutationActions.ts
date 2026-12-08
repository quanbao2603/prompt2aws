/**
 * Lazy-loaded document & page mutation actions (sample creation, rename, duplicate,
 * delete, page add/rename/delete, catalog sync, discovery approval).
 */

import type { Dispatch, MutableRefObject, SetStateAction } from "react";

import type { DocumentApiPort, LocalCanvasApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  FindingAutoFixPreview,
  HistoryCursorDto,
  LayoutResult,
  SampleId,
  VersionSummary,
  WorkbenchTab
} from "../api/types";
import type { CaptureConflictFn, ConflictContext } from "./useConflictRecovery";
import type { RunAiProposalInput } from "./useAiArchitect";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export interface DocMutationCtx {
  api: LocalCanvasApiPort;
  activeDocId: string;
  documents: DocumentSummary[];
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  syncLatestDocState: (
    docId: string,
    doc: ArchitectureDocument | null,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null
  ) => void;
  commitDocState: (
    docId: string,
    doc: ArchitectureDocument,
    rev: number,
    topoFp: string,
    fullFp: string,
    nextLayout: LayoutResult | null,
    opts?: CommitDocOptions
  ) => void;
  setDocuments: Dispatch<SetStateAction<DocumentSummary[]>>;
  setVersions: Dispatch<SetStateAction<VersionSummary[]>>;
  setActiveDoc: Dispatch<SetStateAction<ArchitectureDocument | null>>;
  setRevision: Dispatch<SetStateAction<number>>;
  setTopoFp: Dispatch<SetStateAction<string>>;
  loadDocument: (docId: string) => Promise<void>;
  refreshDocLists: (docId: string) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  isExampleId: (id: string) => boolean;
  showInfo: (msg: string) => void;
}

export async function execResetExample(
  ctx: Pick<DocMutationCtx, "api" | "commitDocState" | "refreshDocLists" | "showInfo">,
  docId: string
) {
  const res = await ctx.api.resetSample(docId), nextLayout = res.layouts[0] ?? null;
  ctx.commitDocState(docId, res.document, res.summary.document_revision, res.topology_fingerprint || nextLayout?.topology_fingerprint || "", res.full_fingerprint || nextLayout?.full_fingerprint || "", nextLayout, { selectDoc: true, clearSelection: true, fit: true });
  await ctx.refreshDocLists(docId);
  ctx.showInfo(`Reset AWS example "${res.summary.title}" to its original layout.`);
}

export async function execSyncCatalog(
  api: LocalCanvasApiPort, setCatalogMode: Dispatch<SetStateAction<string>>,
  setCatalogRevision: Dispatch<SetStateAction<number>>, refreshAll: (preferredDocId?: string) => Promise<void>, showInfo: (msg: string) => void
) {
  const res = await api.syncCatalog();
  setCatalogMode(res.sync.asset_mode); setCatalogRevision((r) => r + 1);
  await refreshAll();
  showInfo(`Synced official AWS Architecture Icons (${res.sync.total_icons} icons, release ${res.sync.release_date ?? "latest"}).`);
}

export async function execApproveDiscoveredDoc(
  api: LocalCanvasApiPort, doc: ArchitectureDocument, documents: DocumentSummary[],
  refreshAll: (preferredDocId?: string) => Promise<void>, onSwitchTab: (tab: WorkbenchTab) => void, showInfo: (msg: string) => void
) {
  const existing = documents.find((d) => d.id === doc.meta.id);
  const docToSave: ArchitectureDocument = existing
    ? { ...doc, document_revision: existing.document_revision + 1 }
    : doc;
  const saved = existing
    ? await api.saveDocument(docToSave, existing.document_revision, "Approved AWS discovery preview", { approveDestructive: true })
    : await api.saveDocument(docToSave, null, "Approved AWS discovery preview");
  await refreshAll(saved.document.id);
  onSwitchTab("canvas");
  showInfo(`Saved discovered architecture "${saved.document.title}" (rev ${saved.document.document_revision}).`);
}

function commitNewDocRes(
  ctx: DocMutationCtx,
  res: { summary: DocumentSummary; document: ArchitectureDocument; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] },
  msg: string
) {
  ctx.commitDocState(res.summary.id, res.document, res.summary.document_revision, res.topology_fingerprint, res.full_fingerprint, res.layouts[0] ?? null, { selectDoc: true, clearSelection: true, fit: true });
  ctx.onSwitchTab("canvas");
  return ctx.refreshDocLists(res.summary.id).then(() => ctx.showInfo(msg));
}

export async function execCreateSample(ctx: DocMutationCtx, sampleId: SampleId, customTitle?: string) {
  let resolvedTitle = customTitle?.trim() || undefined;
  if (sampleId === "blank" && !resolvedTitle) {
    const existing = new Set(ctx.documents.map((d) => d.title.trim().toLowerCase()));
    if (!existing.has("my aws architecture")) resolvedTitle = "My AWS Architecture";
    else {
      let idx = 2;
      while (existing.has(`my aws architecture ${idx}`)) idx += 1;
      resolvedTitle = `My AWS Architecture ${idx}`;
    }
  }
  const res = resolvedTitle ? await ctx.api.createFromSample(sampleId, { title: resolvedTitle }) : await ctx.api.createFromSample(sampleId);
  await commitNewDocRes(
    ctx,
    res,
    sampleId === "blank"
      ? `Created blank project "${res.summary.title}" — all edits are saved across reload.`
      : `Loaded AWS example "${res.summary.title}" (auto-resets on reload; click Save Copy to keep edits).`
  );
}

export async function execRenameDocument(ctx: DocMutationCtx, docId: string, trimmed: string) {
  const cur = ctx.latestDocRef.current;
  const isCurrent = cur.docId === docId && cur.doc !== null;
  const sourceDoc = isCurrent && cur.doc ? cur.doc : await ctx.api.getDocument(docId);
  if (sourceDoc.meta.title.trim() === trimmed) return;
  const expectedRev = isCurrent ? cur.revision : sourceDoc.document_revision;
  const updatedDoc: ArchitectureDocument = { ...sourceDoc, document_revision: expectedRev + 1, meta: { ...sourceDoc.meta, title: trimmed } };
  const saved = await ctx.api.saveDocument(updatedDoc, expectedRev, `Renamed canvas to "${trimmed}"`);
  ctx.setDocuments((prev) => prev.map((d) => (d.id === saved.document.id ? saved.document : d)));
  if (isCurrent) {
    const committedDoc = { ...updatedDoc, document_revision: saved.document.document_revision };
    ctx.syncLatestDocState(docId, committedDoc, saved.document.document_revision, saved.document.topology_fingerprint, saved.document.full_fingerprint, null);
    ctx.setActiveDoc(committedDoc); ctx.setRevision(saved.document.document_revision);
    ctx.setTopoFp(saved.document.topology_fingerprint); ctx.setVersions(await ctx.api.listVersions(docId));
  }
  ctx.showInfo(`Renamed canvas to "${saved.document.title}".`);
}

async function commitPageRes(
  ctx: DocMutationCtx,
  res: { document: ArchitectureDocument; document_revision: number; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] },
  pageId: string,
  opts: CommitDocOptions,
  msg: string
) {
  const nextLayout = res.layouts.find((l) => l.page_id === pageId) ?? res.layouts[0] ?? null;
  ctx.commitDocState(ctx.latestDocRef.current.docId, res.document, res.document_revision, res.topology_fingerprint, res.full_fingerprint, nextLayout, { ...opts, pageId });
  await ctx.refreshDocLists(ctx.latestDocRef.current.docId);
  ctx.showInfo(msg);
}

export async function execAddPage(ctx: DocMutationCtx, name: string, direction?: string) {
  const cur = ctx.latestDocRef.current;
  const res = await ctx.api.addPage(cur.docId, cur.revision, name, direction);
  await commitPageRes(ctx, res, res.page_id, { clearSelection: true, fit: true }, `Added page "${name}".`);
}

export async function execRenamePage(ctx: DocMutationCtx, pageId: string, name: string) {
  const cur = ctx.latestDocRef.current;
  const res = await ctx.api.renamePage(cur.docId, pageId, cur.revision, name);
  await commitPageRes(ctx, res, cur.pageId || pageId, {}, `Renamed page to "${name}".`);
}

export async function execDeletePage(ctx: DocMutationCtx, pageId: string, approved: boolean) {
  const cur = ctx.latestDocRef.current;
  const res = await ctx.api.deletePage(cur.docId, pageId, cur.revision, approved);
  const nextPageId = cur.pageId === pageId ? res.document.pages[0]?.id ?? "page_main" : cur.pageId || res.document.pages[0]?.id || "page_main";
  await commitPageRes(ctx, res, nextPageId, { clearSelection: cur.pageId === pageId, fit: cur.pageId === pageId }, "Deleted page.");
}

export async function execDuplicateDocument(ctx: DocMutationCtx, docId: string, title?: string) {
  const res = await ctx.api.saveCopy(docId, title);
  await commitNewDocRes(ctx, res, `Saved persistent copy "${res.summary.title}" — all edits survive reload.`);
}

export async function execDeleteDocument(ctx: DocMutationCtx, docId: string, expectedRevision: number) {
  const approval = await ctx.api.requestDeleteApproval(docId, expectedRevision);
  const deletedRes = await ctx.api.deleteDocument(docId, expectedRevision, approval.approval_token);
  const nextDocs = await ctx.api.listDocuments();
  ctx.setDocuments(nextDocs);
  if (docId === ctx.activeDocId || docId === ctx.latestDocRef.current.docId) {
    const nextUserDoc = nextDocs.find((d) => !ctx.isExampleId(d.id));
    await ctx.loadDocument(nextUserDoc ? nextUserDoc.id : "");
    if (!nextUserDoc) ctx.onSwitchTab("canvas");
  }
  ctx.showInfo(`Deleted canvas "${deletedRes.deleted.title}".`);
}

async function runBusySafe(
  setBusy: (b: boolean) => void,
  showError: (e: unknown) => void,
  fn: () => Promise<void>,
  onCatch?: (err: unknown) => boolean
) {
  setBusy(true);
  try { await fn(); }
  catch (err) { if (!onCatch?.(err)) showError(err); }
  finally { setBusy(false); }
}

export async function execRestoreVersion(args: {
  api: DocumentApiPort; versionId: string; cur: LatestDocSnapshot;
  refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
}) {
  const { api, versionId, cur, refreshAll, setBusy, showInfo, showError, onRevisionConflict } = args;
  if (!cur.docId) return;
  await runBusySafe(setBusy, showError, async () => {
    await api.restoreVersion(cur.docId, versionId, cur.revision);
    await refreshAll(cur.docId);
    showInfo(`Restored snapshot ${versionId} as a new non-destructive revision.`);
  }, (err) => Boolean(onRevisionConflict?.(err, { source: "version_restore", docId: cur.docId, expectedRevision: cur.revision })));
}

export async function execUndoDocument(args: {
  api: DocumentApiPort; cur: LatestDocSnapshot;
  setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>;
  refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
}) {
  const { api, cur, setHistoryCursor, refreshAll, setBusy, showInfo, showError, onRevisionConflict } = args;
  if (!cur.docId) return;
  await runBusySafe(setBusy, showError, async () => {
    const res = await api.undoDocument(cur.docId, cur.revision);
    setHistoryCursor?.(res.history_cursor);
    await refreshAll(cur.docId);
    showInfo(`Undid to revision ${res.target_version_revision} (r${res.document.document_revision}).`);
  }, (err) => Boolean(onRevisionConflict?.(err, { source: "version_restore", docId: cur.docId, expectedRevision: cur.revision })));
}

export async function execRedoDocument(args: {
  api: DocumentApiPort; cur: LatestDocSnapshot;
  setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>;
  refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
}) {
  const { api, cur, setHistoryCursor, refreshAll, setBusy, showInfo, showError, onRevisionConflict } = args;
  if (!cur.docId) return;
  await runBusySafe(setBusy, showError, async () => {
    const res = await api.redoDocument(cur.docId, cur.revision);
    setHistoryCursor?.(res.history_cursor);
    await refreshAll(cur.docId);
    showInfo(`Redid to revision ${res.target_version_revision} (r${res.document.document_revision}).`);
  }, (err) => Boolean(onRevisionConflict?.(err, { source: "version_restore", docId: cur.docId, expectedRevision: cur.revision })));
}

export async function execSwitchPage(args: {
  api: DocumentApiPort; curDocId: string; pageId: string; onClearSelection: () => void;
  commitDocState: DocMutationCtx["commitDocState"]; setBusy: (busy: boolean) => void; showError: (err: unknown) => void;
}) {
  const { api, curDocId, pageId, onClearSelection, commitDocState, setBusy, showError } = args;
  onClearSelection();
  await runBusySafe(setBusy, showError, async () => {
    const r = await api.getLayout(curDocId, pageId);
    const l = r.layouts.find((x) => x.page_id === pageId) ?? r.layouts[0] ?? null;
    commitDocState(curDocId, r.document, r.document_revision, r.topology_fingerprint || l?.topology_fingerprint || "", r.full_fingerprint || l?.full_fingerprint || "", l, { pageId, clearSelection: true, fit: true });
  });
}

export async function execApproveAutofix(args: {
  api: LocalCanvasApiPort; preview: FindingAutoFixPreview; activeDocId: string; revision: number; topoFp: string;
  clearAutofix: () => void; refreshAll: (preferredDocId?: string) => Promise<void>;
  setBusy: (busy: boolean) => void; showInfo: (msg: string) => void; showError: (err: unknown) => void; captureConflict: CaptureConflictFn;
}) {
  const { api, preview, activeDocId, revision, topoFp, clearAutofix, refreshAll, setBusy, showInfo, showError, captureConflict } = args;
  await runBusySafe(setBusy, showError, async () => {
    const { commitAutofixPreview } = await import("../canvas/autofixPreview");
    const res = await commitAutofixPreview(api, preview, activeDocId, revision, topoFp);
    clearAutofix();
    await refreshAll(res.document.meta.id);
    showInfo(`Committed fix to "${res.document.meta.title}" (r${res.document.document_revision}).`);
  }, (err) => captureConflict(err, { source: "ai_commit", docId: activeDocId, expectedRevision: revision }));
}

export async function execResolveConflict(args: {
  conflict: ConflictContext; rerun: boolean; setResolving: Dispatch<SetStateAction<boolean>>;
  refreshAll: (preferredDocId?: string) => Promise<void>; clearStalePreviews: () => void;
  setConflict: Dispatch<SetStateAction<ConflictContext | null>>; rerunAiProposal: (input: RunAiProposalInput) => Promise<void>;
}) {
  const { conflict, rerun, setResolving, refreshAll, clearStalePreviews, setConflict, rerunAiProposal } = args;
  const retry = conflict.retryAiInput;
  setResolving(true);
  try {
    await refreshAll(conflict.docId || undefined);
    clearStalePreviews();
    setConflict(null);
    if (rerun && retry) await rerunAiProposal(retry);
  } finally {
    setResolving(false);
  }
}
