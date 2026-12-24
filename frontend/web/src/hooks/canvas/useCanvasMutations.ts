/**
 * Thin CAS canvas write mutation hook delegating execution to lazy `canvasMutationActions`.
 */

import { useCallback, useEffect, useMemo, useRef, type MutableRefObject } from "react";

import type { DocumentApiPort } from "../../api/client";
import type { AnnotationKind, CatalogIconEntry, DocumentSummary, LayoutResult, VersionSummary } from "../../api/types";
import type { AlignMode } from "../../canvas/patches/clipboardAlign";
import type { CanvasClipboardSnapshot } from "../../canvas/patches/clipboardSnapshot";
import type { PinElementTarget, QuickConnectDirection } from "../../canvas/patches/pinPatchBuilder";
import type { DeleteElementTarget } from "../../canvas/patches/topologyPatchBuilder";
import type { NodeReparentMove } from "../../canvas/viewportInteraction";
import type { MutationExecCtx } from "../actions/canvasMutationActions";
import { useCanvasEdgeMutations, type SelectedElement } from "./useCanvasEdgeMutations";
import type { CaptureConflictFn } from "../ai/useConflictRecovery";
import type { CommitDocOptions, LatestDocSnapshot } from "../document/useWorkspaceDocs";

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

const loadActions = () => import("../actions/canvasMutationActions");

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
    <A extends unknown[]>(fn: (m: typeof import("../actions/canvasMutationActions"), ctx: MutationExecCtx, snap: LatestDocSnapshot, ...a: A) => Promise<void>) =>
      (...a: A) => withBusy(async () => fn(await loadActions(), getCtx(), latestDocRef.current, ...a)),
    [withBusy, getCtx, latestDocRef]
  );

  const staticMut = useMemo(() => {
    const voidMut = <A extends unknown[]>(
      fn: (m: typeof import("../actions/canvasMutationActions"), ctx: MutationExecCtx, snap: LatestDocSnapshot, ...a: A) => Promise<void>
    ) => (...a: A) => { void runMut(fn)(...a); };
    return {
      handlePinElements: (items: PinElementTarget[]) => (items.length ? runMut((m, c, s) => m.execPinElements(c, s, items))() : Promise.resolve()),
      handleQuickConnectService: voidMut((m, c, s, src: string, dir: QuickConnectDirection, entry: CatalogIconEntry) => m.execQuickConnectService(c, s, src, dir, entry)),
      handleAutoLayout: voidMut((m, c, s) => m.execAutoLayout(c, s, true)),
      handleClearPinsAutoLayout: voidMut((m, c, s) => m.execAutoLayout(c, s, false)),
      handleUpdateNode: voidMut((m, c, s, id: string, ch: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> }) => m.execUpdateElementMeta(c, s, "node", id, ch)),
      handleUpdateContainer: voidMut((m, c, s, id: string, ch: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> }) => m.execUpdateElementMeta(c, s, "container", id, ch)),
      handleMoveNodeParent: voidMut((m, c, s, nid: string, pid: string | null, pos?: { x: number; y: number }) => m.execMoveNodeParent(c, s, nid, pid, pos)),
      handleReparentNodes: voidMut((m, c, s, moves: NodeReparentMove[]) => m.execReparentNodesBatch(c, s, moves)),
      handleDeleteElements: (items: DeleteElementTarget[]) => { if (items.length) void runMut((m, c, s) => m.execDeleteElements(c, s, items))(); },
      handleDeleteElement: (type: "node" | "container" | "edge" | "annotation", id: string) => void runMut((m, c, s) => m.execDeleteElements(c, s, [{ type, id }]))(),
      handleAddAnnotation: voidMut((m, c, s, kind: AnnotationKind, text?: string) => m.execAddAnnotation(c, s, kind, text)),
      handleUpdateAnnotation: voidMut((m, c, s, id: string, ch: { kind?: AnnotationKind; text?: string; attach_to?: string | null; parent?: string | null }) => m.execUpdateAnnotation(c, s, id, ch)),
      handleAlignSelected: (ids: string[], mode: AlignMode) => runMut((m, c, s) => m.execAlignSelected(c, s, ids, mode))()
    };
  }, [runMut]);
  const handleAddCatalogService = useCallback((entry: CatalogIconEntry) => void runMut((m, c, s) => m.execAddCatalogService(c, s, entry, selected, viewportCenterRef.current))(), [runMut, selected, viewportCenterRef]);
  const handleAddCatalogServiceAt = useCallback((entry: CatalogIconEntry, parentId: string | null, position: { x: number; y: number }) => void runMut((m, c, s) => m.execAddCatalogService(c, s, entry, selected, viewportCenterRef.current, { parentId, position }))(), [runMut, selected, viewportCenterRef]);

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
    ...staticMut,
    handleAddCatalogService, handleAddCatalogServiceAt,
    handleCopySelected, handlePasteClipboard, handleDuplicateSelected,
    ...edgeMutations
  };
}
