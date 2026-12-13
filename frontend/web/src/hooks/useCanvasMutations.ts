/**
 * Thin CAS canvas write mutation hook delegating execution to lazy `canvasMutationActions`.
 */

import { useCallback, useEffect, useRef, type MutableRefObject } from "react";

import type { DocumentApiPort } from "../api/client";
import type { AnnotationKind, CatalogIconEntry, DocumentSummary, LayoutResult, VersionSummary } from "../api/types";
import type { AlignMode } from "../canvas/clipboardAlign";
import type { CanvasClipboardSnapshot } from "../canvas/clipboardSnapshot";
import type { PinElementTarget, QuickConnectDirection } from "../canvas/pinPatchBuilder";
import type { DeleteElementTarget } from "../canvas/topologyPatchBuilder";
import type { MutationExecCtx } from "./canvasMutationActions";
import { useCanvasEdgeMutations, type SelectedElement } from "./useCanvasEdgeMutations";
import type { CaptureConflictFn } from "./useConflictRecovery";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export type { SelectedElement };

export interface UseCanvasMutationsOptions {
  api: DocumentApiPort;
  activeDocId?: string;
  selected: SelectedElement | null;
  setSelected: (sel: SelectedElement | null) => void;
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  viewportCenterRef: MutableRefObject<(() => { x: number; y: number }) | null>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  commitDocState: (docId: string, doc: NonNullable<LatestDocSnapshot["doc"]>, rev: number, topoFp: string, fullFp: string, layout: LayoutResult | null, opts?: CommitDocOptions) => void;
  setDocuments: React.Dispatch<React.SetStateAction<DocumentSummary[]>>;
  setVersions: React.Dispatch<React.SetStateAction<VersionSummary[]>>;
  refreshDocLists: (docId: string) => Promise<void>;
  loadDocument: (docId: string) => Promise<void>;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}

const loadActions = () => import("./canvasMutationActions");

export function useCanvasMutations(opts: UseCanvasMutationsOptions) {
  const {
    api, activeDocId, selected, setSelected, latestDocRef, viewportCenterRef, enqueueWrite,
    commitDocState, setDocuments, setVersions, refreshDocLists, loadDocument,
    setBusy, showInfo, showError, onRevisionConflict
  } = opts;
  const clipboardRef = useRef<CanvasClipboardSnapshot | null>(null);
  const copyPendingRef = useRef<Promise<unknown> | null>(null);
  const clipboardMetaRef = useRef<{ docId: string; pageId: string }>({ docId: "", pageId: "" });
  const pasteCountRef = useRef(0);

  useEffect(() => {
    if (clipboardMetaRef.current.docId && clipboardMetaRef.current.docId !== (activeDocId ?? "")) {
      clipboardRef.current = null;
      copyPendingRef.current = null;
      clipboardMetaRef.current = { docId: "", pageId: "" };
      pasteCountRef.current = 0;
    }
  }, [activeDocId]);

  const getCtx = useCallback((): MutationExecCtx => ({
    api, commitDocState, setSelected, setDocuments, setVersions, refreshDocLists, loadDocument, showInfo, showError
  }), [api, commitDocState, setSelected, setDocuments, setVersions, refreshDocLists, loadDocument, showInfo, showError]);

  const withBusy = useCallback(
    (fn: () => Promise<void>) =>
      enqueueWrite(async () => {
        setBusy(true);
        try {
          await fn();
        } catch (err) {
          const cur = latestDocRef.current;
          if (!onRevisionConflict?.(err, { source: "canvas_mutation", docId: cur.docId, expectedRevision: cur.revision })) {
            showError(err);
          }
        } finally {
          setBusy(false);
        }
      }),
    [enqueueWrite, latestDocRef, onRevisionConflict, setBusy, showError]
  );

  const edgeMutations = useCanvasEdgeMutations({ latestDocRef, getCtx, withBusy });

  const runMut = useCallback(
    <A extends unknown[]>(fn: (m: typeof import("./canvasMutationActions"), ctx: MutationExecCtx, snap: LatestDocSnapshot, ...a: A) => Promise<void>) =>
      (...a: A) => withBusy(async () => fn(await loadActions(), getCtx(), latestDocRef.current, ...a)),
    [withBusy, getCtx, latestDocRef]
  );

  const handlePinElements = useCallback((items: PinElementTarget[]) => (items.length ? runMut((m, c, s) => m.execPinElements(c, s, items))() : Promise.resolve()), [runMut]);
  const handleAddCatalogService = useCallback((entry: CatalogIconEntry) => void runMut((m, c, s) => m.execAddCatalogService(c, s, entry, selected, viewportCenterRef.current))(), [runMut, selected, viewportCenterRef]);
  const handleQuickConnectService = useCallback((src: string, dir: QuickConnectDirection, entry: CatalogIconEntry) => void runMut((m, c, s) => m.execQuickConnectService(c, s, src, dir, entry))(), [runMut]);
  const handleAutoLayout = useCallback(() => void runMut((m, c, s) => m.execAutoLayout(c, s, true))(), [runMut]);
  const handleClearPinsAutoLayout = useCallback(() => void runMut((m, c, s) => m.execAutoLayout(c, s, false))(), [runMut]);
  const handleUpdateNode = useCallback((id: string, ch: { label?: string; subtitle?: string | null; parent?: string | null }) => void runMut((m, c, s) => m.execUpdateElementMeta(c, s, "node", id, ch))(), [runMut]);
  const handleUpdateContainer = useCallback((id: string, ch: { label?: string; subtitle?: string | null; parent?: string | null }) => void runMut((m, c, s) => m.execUpdateElementMeta(c, s, "container", id, ch))(), [runMut]);
  const handleMoveNodeParent = useCallback((nid: string, pid: string | null, pos?: { x: number; y: number }) => void runMut((m, c, s) => m.execMoveNodeParent(c, s, nid, pid, pos))(), [runMut]);
  const handleDeleteElements = useCallback((items: DeleteElementTarget[]) => { if (items.length) void runMut((m, c, s) => m.execDeleteElements(c, s, items))(); }, [runMut]);
  const handleDeleteElement = useCallback((type: "node" | "container" | "edge" | "annotation", id: string) => handleDeleteElements([{ type, id }]), [handleDeleteElements]);
  const handleAddAnnotation = useCallback((kind: AnnotationKind, text?: string) => void runMut((m, c, s) => m.execAddAnnotation(c, s, kind, text))(), [runMut]);
  const handleUpdateAnnotation = useCallback((id: string, ch: { kind?: AnnotationKind; text?: string; attach_to?: string | null; parent?: string | null }) => void runMut((m, c, s) => m.execUpdateAnnotation(c, s, id, ch))(), [runMut]);
  const handleAlignSelected = useCallback((ids: string[], mode: AlignMode) => runMut((m, c, s) => m.execAlignSelected(c, s, ids, mode))(), [runMut]);

  const handleCopySelected = useCallback((ids: string[]) => {
    const snapCur = { ...latestDocRef.current };
    copyPendingRef.current = loadActions().then(({ captureSnapForIds }) => {
      const snap = captureSnapForIds(snapCur, ids);
      if (!snap) return;
      clipboardRef.current = snap;
      clipboardMetaRef.current = { docId: snapCur.docId, pageId: snapCur.pageId };
      pasteCountRef.current = 0;
      showInfo(`Copied ${snap.containers.length + snap.nodes.length} element(s).`);
    });
  }, [latestDocRef, showInfo]);

  const handlePasteClipboard = useCallback(() => {
    const curAtPaste = latestDocRef.current;
    if (!clipboardRef.current && !copyPendingRef.current) return;
    void withBusy(async () => {
      const actions = await loadActions();
      if (!clipboardRef.current && copyPendingRef.current) await copyPendingRef.current;
      const snap = clipboardRef.current;
      if (!snap || (clipboardMetaRef.current.docId && clipboardMetaRef.current.docId !== curAtPaste.docId)) { clipboardRef.current = null; return; }
      pasteCountRef.current += 1;
      await actions.execDuplicateFromSnapshot(getCtx(), latestDocRef.current, snap, pasteCountRef.current, Boolean(clipboardMetaRef.current.pageId && clipboardMetaRef.current.pageId !== curAtPaste.pageId));
    });
  }, [withBusy, getCtx, latestDocRef]);

  const handleDuplicateSelected = useCallback((ids: string[]) => {
    const cur = latestDocRef.current;
    void withBusy(async () => {
      const { captureSnapForIds, execDuplicateFromSnapshot } = await loadActions();
      const snap = captureSnapForIds(cur, ids);
      if (snap) await execDuplicateFromSnapshot(getCtx(), latestDocRef.current, snap, 1, false);
    });
  }, [withBusy, getCtx, latestDocRef]);

  return {
    handlePinElements, handleAddCatalogService, handleQuickConnectService, handleAutoLayout,
    handleClearPinsAutoLayout, handleUpdateNode, handleUpdateContainer, handleMoveNodeParent,
    handleDeleteElement, handleDeleteElements, handleAddAnnotation, handleUpdateAnnotation,
    handleAlignSelected, handleCopySelected,
    handlePasteClipboard, handleDuplicateSelected,
    ...edgeMutations
  };
}
