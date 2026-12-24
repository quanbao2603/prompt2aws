/**
 * Lazy-loaded document & page mutation actions (sample creation, rename, duplicate,
 * delete, page add/rename/delete, catalog sync, discovery approval).
 */

import type { Dispatch, MutableRefObject, SetStateAction } from "react";

import type { AiApiPort, CatalogApiPort, DocumentApiPort, DocumentReadApiPort, DriftSyncApiPort } from "../../api/client";
import type {
  ArchitectureDocument,
  DocumentSummary,
  FindingAutoFixPreview,
  HistoryCursorDto,
  LayoutResult,
  SampleId,
  VersionSummary,
  WorkbenchTab
} from "../../api/types";
import type {
  CaptureConflictFn,
  CommitDocFn,
  CommitDocOptions,
  ConflictContext,
  LatestDocSnapshot,
  RunAiProposalInput
} from "../../canvas/canvasStateTypes";

export type DocumentActionsApiPort = DocumentApiPort & Pick<DriftSyncApiPort, "importIacPreview">;

export interface DocMutationCtx {
  api: DocumentActionsApiPort;
  activeDocId: string;
  documents: DocumentSummary[];
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  commitDocState: CommitDocFn;
  setDocuments: Dispatch<SetStateAction<DocumentSummary[]>>;
  setVersions: Dispatch<SetStateAction<VersionSummary[]>>;
  loadDocument: (docId: string) => Promise<void>;
  refreshDocLists: (docId: string) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  onSwitchTab: (tab: WorkbenchTab) => void;
  isExampleId: (id: string) => boolean;
  showInfo: (msg: string) => void;
}

export async function execResetExample(
  ctx: Pick<DocMutationCtx, "commitDocState" | "refreshDocLists" | "showInfo"> & {
    api: Pick<DocumentReadApiPort, "resetSample">;
  },
  docId: string
) {
  const res = await ctx.api.resetSample(docId);
  await commitNewDocRes(ctx as DocMutationCtx, res, `Reset AWS example "${res.summary.title}".`);
}

export async function execSyncCatalog(
  api: Pick<CatalogApiPort, "syncCatalog">, setCatalogMode: Dispatch<SetStateAction<string>>,
  setCatalogRevision: Dispatch<SetStateAction<number>>, refreshAll: (preferredDocId?: string) => Promise<void>, showInfo: (msg: string) => void
) {
  const res = await api.syncCatalog();
  setCatalogMode(res.sync.asset_mode); setCatalogRevision((r) => r + 1);
  await refreshAll();
  showInfo(`Synced ${res.sync.total_icons} AWS icons (${res.sync.release_date ?? "latest"}).`);
}

export async function execApproveDiscoveredDoc(
  api: Pick<DocumentApiPort, "saveDocument">, doc: ArchitectureDocument, documents: DocumentSummary[],
  refreshAll: (preferredDocId?: string) => Promise<void>, onSwitchTab: (tab: WorkbenchTab) => void, showInfo: (msg: string) => void
) {
  const existing = documents.find((d) => d.id === doc.meta.id);
  const saved = existing
    ? await api.saveDocument(doc, existing.document_revision, "Approved AWS discovery preview", { approveDestructive: true })
    : await api.saveDocument(doc, null, "Approved AWS discovery preview");
  await refreshAll(saved.document.id);
  onSwitchTab("canvas");
  showInfo(`Saved "${saved.document.title}" (r${saved.document.document_revision}).`);
}

function commitNewDocRes(
  ctx: DocMutationCtx,
  res: { summary: DocumentSummary; document: ArchitectureDocument; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] },
  msg: string
) {
  ctx.commitDocState(res.summary.id, res.document, res.summary.document_revision, res.topology_fingerprint, res.full_fingerprint, res.layouts[0] ?? null, { selectDoc: true, clearSelection: true, fit: true });
  ctx.onSwitchTab?.("canvas");
  return ctx.refreshDocLists(res.summary.id).then(() => ctx.showInfo(msg));
}

export function nextBlankCanvasTitle(documents: readonly DocumentSummary[]): string {
  const existing = new Set(documents.map((d) => d.title.trim().toLowerCase()));
  if (!existing.has("my aws architecture")) return "My AWS Architecture";
  let idx = 2;
  while (existing.has(`my aws architecture ${idx}`)) idx += 1;
  return `My AWS Architecture ${idx}`;
}

export async function ensureActiveBlankDoc(
  ctx: { api: Pick<DocumentApiPort, "listDocuments" | "createFromSample">; commitDocState: CommitDocFn; documents?: readonly DocumentSummary[] }
): Promise<LatestDocSnapshot> {
  const docs = ctx.documents ?? (await ctx.api.listDocuments());
  const res = await ctx.api.createFromSample("blank", { title: nextBlankCanvasTitle(docs) });
  const nextLayout = res.layouts[0] ?? null;
  const pageId = nextLayout?.page_id ?? res.document.pages[0]?.id ?? "page_main";
  ctx.commitDocState(
    res.summary.id,
    res.document,
    res.summary.document_revision,
    res.topology_fingerprint,
    res.full_fingerprint,
    nextLayout,
    { selectDoc: true, pageId }
  );
  return {
    docId: res.summary.id,
    revision: res.summary.document_revision,
    topoFp: res.topology_fingerprint,
    fullFp: res.full_fingerprint,
    pageId,
    doc: res.document,
    layout: nextLayout
  };
}

export async function execCreateSample(ctx: DocMutationCtx, sampleId: SampleId, customTitle?: string) {
  let resolvedTitle = customTitle?.trim() || undefined;
  if (sampleId === "blank" && !resolvedTitle) {
    resolvedTitle = nextBlankCanvasTitle(ctx.documents);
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

export async function execRenameDocument(
  ctx: Pick<
    DocMutationCtx,
    "latestDocRef" | "setDocuments" | "commitDocState" | "setVersions" | "showInfo"
  > & { api: Pick<DocumentApiPort, "getDocument" | "saveDocument" | "listVersions"> },
  docId: string,
  trimmed: string
) {
  const cur = ctx.latestDocRef.current;
  const isCurrent = cur.docId === docId && cur.doc !== null;
  const sourceDoc = isCurrent && cur.doc ? cur.doc : await ctx.api.getDocument(docId);
  if (sourceDoc.meta.title.trim() === trimmed) return;
  const expectedRev = isCurrent ? cur.revision : sourceDoc.document_revision;
  const updatedDoc: ArchitectureDocument = { ...sourceDoc, meta: { ...sourceDoc.meta, title: trimmed } };
  const saved = await ctx.api.saveDocument(updatedDoc, expectedRev, `Renamed canvas to "${trimmed}"`);
  ctx.setDocuments((prev) => prev.map((d) => (d.id === saved.document.id ? saved.document : d)));
  if (isCurrent) {
    const committedDoc = { ...updatedDoc, document_revision: saved.document.document_revision };
    ctx.commitDocState(
      docId,
      committedDoc,
      saved.document.document_revision,
      saved.document.topology_fingerprint,
      saved.document.full_fingerprint,
      cur.layout,
      { summary: saved.document }
    );
    ctx.setVersions(await ctx.api.listVersions(docId));
  }
  ctx.showInfo(`Renamed canvas to "${saved.document.title}".`);
}

async function commitPageRes(
  ctx: DocMutationCtx,
  docId: string,
  res: { document: ArchitectureDocument; document_revision: number; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] },
  pageId: string,
  opts: CommitDocOptions,
  msg: string
) {
  const nextLayout = res.layouts.find((l) => l.page_id === pageId) ?? res.layouts[0] ?? null;
  ctx.commitDocState(docId, res.document, res.document_revision, res.topology_fingerprint, res.full_fingerprint, nextLayout, { ...opts, pageId });
  await ctx.refreshDocLists(docId);
  ctx.showInfo(msg);
}

export async function execAddPage(ctx: DocMutationCtx, name: string, direction?: string) {
  const cur = ctx.latestDocRef.current.docId ? ctx.latestDocRef.current : await ensureActiveBlankDoc(ctx);
  const res = await ctx.api.addPage(cur.docId, cur.revision, name, direction);
  await commitPageRes(ctx, cur.docId, res, res.page_id, { clearSelection: true, fit: true }, `Added page "${name}".`);
}

export async function execRenamePage(ctx: DocMutationCtx, pageId: string, name: string) {
  const cur = ctx.latestDocRef.current.docId ? ctx.latestDocRef.current : await ensureActiveBlankDoc(ctx);
  const targetPageId = cur.doc?.pages.some((p) => p.id === pageId) ? pageId : (cur.pageId || pageId);
  const res = await ctx.api.renamePage(cur.docId, targetPageId, cur.revision, name);
  await commitPageRes(ctx, cur.docId, res, targetPageId, {}, `Renamed page to "${name}".`);
}

export async function execDeletePage(ctx: DocMutationCtx, pageId: string, approved: boolean) {
  const cur = ctx.latestDocRef.current;
  const res = await ctx.api.deletePage(cur.docId, pageId, cur.revision, approved);
  const nextPageId = cur.pageId === pageId ? res.document.pages[0]?.id ?? "page_main" : cur.pageId || res.document.pages[0]?.id || "page_main";
  await commitPageRes(ctx, cur.docId, res, nextPageId, { clearSelection: cur.pageId === pageId, fit: cur.pageId === pageId }, "Deleted page.");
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

function activePageArg(cur: LatestDocSnapshot): string | undefined {
  const firstPageId = cur.doc?.pages?.[0]?.id;
  return cur.pageId && firstPageId && cur.pageId !== firstPageId ? cur.pageId : undefined;
}

async function execHistoryStep<R extends {
  document: ArchitectureDocument;
  layouts?: LayoutResult[];
  topology_fingerprint?: string;
  full_fingerprint?: string;
  summary?: DocumentSummary | null;
}>(
  args: {
    api: DocumentApiPort; cur: LatestDocSnapshot;
    commitDocState?: DocMutationCtx["commitDocState"];
    refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
    showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
  },
  call: (pageArg?: string) => Promise<R>,
  formatMsg: (res: R) => string
) {
  const { cur, commitDocState, refreshAll, setBusy, showInfo, showError, onRevisionConflict } = args;
  if (!cur.docId) return;
  await runBusySafe(setBusy, showError, async () => {
    const res = await call(activePageArg(cur));
    if (res.layouts && commitDocState) {
      const nextLayout = res.layouts.find((l) => l.page_id === cur.pageId) ?? res.layouts[0] ?? null;
      commitDocState(
        cur.docId, res.document, res.document.document_revision,
        res.topology_fingerprint || nextLayout?.topology_fingerprint || "",
        res.full_fingerprint || nextLayout?.full_fingerprint || "",
        nextLayout, { pageId: nextLayout?.page_id, fit: false, summary: res.summary ?? undefined }
      );
    } else {
      await refreshAll(cur.docId);
    }
    showInfo(formatMsg(res));
  }, (err) => Boolean(onRevisionConflict?.(err, { source: "version_restore", docId: cur.docId, expectedRevision: cur.revision })));
}

export async function execRestoreVersion(args: {
  api: DocumentApiPort; versionId: string; cur: LatestDocSnapshot;
  commitDocState?: DocMutationCtx["commitDocState"];
  refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
}) {
  await execHistoryStep(
    args,
    (p) => (p ? args.api.restoreVersion(args.cur.docId, args.versionId, args.cur.revision, p) : args.api.restoreVersion(args.cur.docId, args.versionId, args.cur.revision)),
    () => `Restored ${args.versionId}.`
  );
}

type CursorMoveArgs = {
  api: DocumentApiPort; cur: LatestDocSnapshot;
  commitDocState?: DocMutationCtx["commitDocState"];
  setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>;
  refreshAll: (preferredDocId?: string) => Promise<void>; setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void; showError: (err: unknown) => void; onRevisionConflict?: CaptureConflictFn;
};

const execCursorMove = (args: CursorMoveArgs, dir: "undo" | "redo") =>
  execHistoryStep(
    args,
    async (p) => {
      const fn = dir === "undo" ? args.api.undoDocument : args.api.redoDocument;
      const r = p ? await fn.call(args.api, args.cur.docId, args.cur.revision, p) : await fn.call(args.api, args.cur.docId, args.cur.revision);
      args.setHistoryCursor?.(r.history_cursor);
      return r;
    },
    (r) => `${dir === "undo" ? "Undid" : "Redid"} to revision ${r.target_version_revision} (doc r${r.document.document_revision}).`
  );

export const execUndoDocument = (args: CursorMoveArgs) => execCursorMove(args, "undo");
export const execRedoDocument = (args: CursorMoveArgs) => execCursorMove(args, "redo");

export async function execSwitchPage(args: {
  api: Pick<DocumentReadApiPort, "getLayout">; curDocId: string; pageId: string; onClearSelection: () => void;
  commitDocState: DocMutationCtx["commitDocState"]; setBusy: (busy: boolean) => void; showError: (err: unknown) => void;
  pushHistory?: boolean; skipUrlSync?: boolean;
}) {
  const { api, curDocId, pageId, onClearSelection, commitDocState, setBusy, showError, pushHistory, skipUrlSync } = args;
  onClearSelection();
  await runBusySafe(setBusy, showError, async () => {
    const r = await api.getLayout(curDocId, pageId);
    const l = r.layouts.find((x) => x.page_id === pageId) ?? r.layouts[0] ?? null;
    commitDocState(curDocId, r.document, r.document_revision, r.topology_fingerprint || l?.topology_fingerprint || "", r.full_fingerprint || l?.full_fingerprint || "", l, { pageId, clearSelection: true, fit: true, pushHistory, skipUrlSync });
  });
}

export async function execApproveAutofix(args: {
  api: AiApiPort; preview: FindingAutoFixPreview; activeDocId: string; revision: number; topoFp: string;
  clearAutofix: () => void; refreshAll: (preferredDocId?: string) => Promise<void>;
  setBusy: (busy: boolean) => void; showInfo: (msg: string) => void; showError: (err: unknown) => void; captureConflict: CaptureConflictFn;
}) {
  const { api, preview, activeDocId, revision, topoFp, clearAutofix, refreshAll, setBusy, showInfo, showError, captureConflict } = args;
  await runBusySafe(setBusy, showError, async () => {
    const { commitAutofixPreview } = await import("../../canvas/patches/autofixPreview");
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
