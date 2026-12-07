/**
 * Serial CAS canvas write mutations using Rust atomic commands (`addElementAtomic`,
 * `autoLayoutAtomic`) and targeted pin-only `LayoutPatch` (`P0-8`).
 */

import { useCallback, useEffect, useRef, type MutableRefObject } from "react";

import { isRevisionConflictError, type DocumentApiPort } from "../api/client";
import type { AddElementRequest, CatalogIconEntry, DocumentSummary, LayoutResult, VersionSummary } from "../api/types";
import {
  buildBatchDeleteElementsTopologyPatch, buildBatchPinLayoutPatch,
  buildUpdateContainerTopologyPatch, buildUpdateNodeTopologyPatch,
  captureClipboardSnapshot, computeDirectionalPosition,
  type AlignMode, type CanvasClipboardSnapshot, type DeleteElementTarget,
  type PinElementTarget, type QuickConnectDirection
} from "../canvas/layoutAdapter";
import {
  pickPage, useCanvasEdgeMutations,
  type EnqueueLayoutMutation, type EnqueueTopologyMutation, type SelectedElement
} from "./useCanvasEdgeMutations";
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

const pickLayout = (layouts: LayoutResult[], pageId: string): LayoutResult | null =>
  layouts.find((l) => l.page_id === pageId) ?? layouts[0] ?? null;

function computeViewportPinPosition(getCenter: (() => { x: number; y: number }) | null, layout: LayoutResult | null, elementType: "node" | "container"): { x: number; y: number } | undefined {
  if (!getCenter) return undefined;
  const center = getCenter();
  let x = Math.round(center.x - (elementType === "node" ? 32 : 140));
  let y = Math.round(center.y - (elementType === "node" ? 32 : 90));
  const occ = Object.values(elementType === "node" ? layout?.nodes ?? {} : layout?.containers ?? {}).map((v) => "body_rect" in v ? v.body_rect : v.outer_rect);
  for (let i = 0; i < 8 && occ.some((r) => Math.abs(r.x - x) < 22 && Math.abs(r.y - y) < 22); i += 1) {
    x += 28; y += 28;
  }
  return { x, y };
}

export function useCanvasMutations(opts: UseCanvasMutationsOptions) {
  const {
    api, activeDocId, selected, setSelected, latestDocRef, viewportCenterRef, enqueueWrite,
    commitDocState, setDocuments, setVersions, refreshDocLists, loadDocument,
    setBusy, showInfo, showError, onRevisionConflict
  } = opts;
  const clipboardRef = useRef<CanvasClipboardSnapshot | null>(null);
  const clipboardMetaRef = useRef<{ docId: string; pageId: string }>({ docId: "", pageId: "" });
  const pasteCountRef = useRef(0);

  useEffect(() => {
    if (clipboardMetaRef.current.docId && clipboardMetaRef.current.docId !== (activeDocId ?? "")) {
      clipboardRef.current = null;
      clipboardMetaRef.current = { docId: "", pageId: "" };
      pasteCountRef.current = 0;
    }
  }, [activeDocId]);

  const withBusy = useCallback(
    (fn: () => Promise<void>) =>
      enqueueWrite(async () => {
        setBusy(true);
        try {
          await fn();
        } catch (err) {
          const cur = latestDocRef.current;
          const handled = onRevisionConflict?.(err, {
            source: "canvas_mutation",
            docId: cur.docId,
            expectedRevision: cur.revision
          });
          if (!handled) showError(err);
        } finally {
          setBusy(false);
        }
      }),
    [enqueueWrite, latestDocRef, onRevisionConflict, setBusy, showError]
  );

  const applyCommit = useCallback(
    async (
      cur: LatestDocSnapshot,
      res: { document: NonNullable<LatestDocSnapshot["doc"]>; summary: DocumentSummary; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] },
      msg: string,
      opts?: { fit?: boolean; select?: SelectedElement; refresh?: boolean }
    ) => {
      commitDocState(cur.docId, res.document, res.summary.document_revision, res.topology_fingerprint, res.full_fingerprint, pickLayout(res.layouts, cur.pageId), { pageId: cur.pageId, ...(opts?.fit ? { fit: true } : {}) });
      if (opts?.select) setSelected(opts.select);
      if (opts?.refresh === false) {
        setDocuments((prev) => prev.map((d) => (d.id === res.summary.id ? res.summary : d)));
        setVersions(await api.listVersions(cur.docId));
      } else {
        await refreshDocLists(cur.docId);
      }
      showInfo(msg);
    },
    [api, commitDocState, setSelected, setDocuments, setVersions, refreshDocLists, showInfo]
  );

  const enqueueLayoutMutation = useCallback<EnqueueLayoutMutation>(
    (buildPayload) =>
      withBusy(async () => {
        const cur = latestDocRef.current;
        const built = cur.docId ? buildPayload(cur) : null;
        if (!built) return;
        try {
          await applyCommit(cur, await api.applyLayoutPatch(cur.docId, built.payload), built.successMsg, { refresh: false });
        } catch (err) {
          if (!isRevisionConflictError(err)) void loadDocument(cur.docId);
          throw err;
        }
      }),
    [withBusy, api, latestDocRef, applyCommit, loadDocument]
  );

  const enqueueTopologyMutation = useCallback<EnqueueTopologyMutation>(
    (buildPayload) =>
      withBusy(async () => {
        const cur = latestDocRef.current;
        const built = cur.docId && cur.doc ? buildPayload(cur) : null;
        if (!built) return;
        built.onBeforeApply?.();
        await applyCommit(cur, await api.applyTopologyPatch(cur.docId, built.payload), built.successMsg);
      }),
    [withBusy, api, latestDocRef, applyCommit]
  );

  const edgeMutations = useCanvasEdgeMutations({
    latestDocRef, setSelected, enqueueLayoutMutation, enqueueTopologyMutation, showInfo, showError
  });

  const handlePinElements = useCallback(
    (items: PinElementTarget[]) => {
      if (items.length === 0) return Promise.resolve();
      return enqueueLayoutMutation((cur) => ({
        payload: buildBatchPinLayoutPatch(cur.pageId, cur.revision, cur.fullFp, items, `drag-${Date.now()}`),
        successMsg: items.length === 1
          ? `Saved position for "${items[0].id}" at (${Math.round(items[0].x)}, ${Math.round(items[0].y)}).`
          : `Saved positions for ${items.length} elements.`
      }));
    },
    [enqueueLayoutMutation]
  );

  const runAtomicAdd = useCallback(
    (buildReq: (cur: LatestDocSnapshot) => { req: AddElementRequest; message: (doc: NonNullable<LatestDocSnapshot["doc"]>, addedId: string, addedType: "node" | "container") => string } | null) =>
      void withBusy(async () => {
        const cur = latestDocRef.current;
        const built = cur.docId && cur.doc ? buildReq(cur) : null;
        if (!built) return;
        const res = await api.addElementAtomic(cur.docId, built.req);
        await applyCommit(cur, res, built.message(res.document, res.added_id, res.added_type), { select: { type: res.added_type, id: res.added_id } });
      }),
    [withBusy, api, latestDocRef, applyCommit]
  );

  const handleAddCatalogService = useCallback(
    (entry: CatalogIconEntry) => {
      const selectedContainerId = selected?.type === "container" ? selected.id : null;
      const isGroup = entry.kind.toLowerCase() === "group";
      const elementType = isGroup ? "container" : "node";
      runAtomicAdd((cur) => ({
        req: {
          expected_document_revision: cur.revision, page_id: cur.pageId, element_type: elementType,
          catalog_entry_id: entry.id, slug: entry.slug, label: entry.name,
          preferred_parent_id: isGroup ? selectedContainerId : null,
          pin_position: elementType === "node" ? computeViewportPinPosition(viewportCenterRef.current, cur.layout, "node") : undefined,
          request_id: `web-add-${Date.now()}`
        },
        message: (doc, addedId, addedType) => {
          if (addedType === "container") {
            const added = pickPage(doc, cur.pageId)?.topology?.containers?.find((c) => c.id === addedId);
            return `Added AWS container "${entry.name}" (${added?.kind ?? "container"})${added?.parent ? ` inside "${added.parent}"` : ""}.`;
          }
          return `Added AWS service "${entry.name}" via Rust atomic command.`;
        }
      }));
    },
    [selected, viewportCenterRef, runAtomicAdd]
  );

  const handleQuickConnectService = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, entry: CatalogIconEntry) => {
      runAtomicAdd((cur) => {
        const sourceNode = pickPage(cur.doc, cur.pageId)?.topology?.nodes?.find((n) => n.id === sourceNodeId);
        if (!sourceNode) return null;
        const sourceRect = cur.layout?.nodes?.[sourceNodeId]?.body_rect ?? null;
        return {
          req: {
            expected_document_revision: cur.revision, page_id: cur.pageId, element_type: "node",
            catalog_entry_id: entry.id, slug: entry.slug, label: entry.name,
            quick_connect_from: { source_node_id: sourceNodeId },
            pin_position: sourceRect ? computeDirectionalPosition(sourceRect, direction) : undefined,
            request_id: `web-qconn-${Date.now()}`
          },
          message: () => `Connected "${sourceNode.label}" -> "${entry.name}".`
        };
      });
    },
    [runAtomicAdd]
  );

  const runDocAtomic = useCallback(
    (exec: (cur: LatestDocSnapshot) => Promise<{ document: NonNullable<LatestDocSnapshot["doc"]>; summary: DocumentSummary; topology_fingerprint: string; full_fingerprint: string; layouts: LayoutResult[] }>, msg: string, fit = false) =>
      void withBusy(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !cur.doc) return;
        try {
          await applyCommit(cur, await exec(cur), msg, { fit });
        } catch (err) {
          if (!isRevisionConflictError(err)) void loadDocument(cur.docId);
          throw err;
        }
      }),
    [withBusy, latestDocRef, applyCommit, loadDocument]
  );

  const handleAutoLayout = useCallback(
    () =>
      runDocAtomic(
        (cur) =>
          api.autoLayoutAtomic(cur.docId, {
            expected_document_revision: cur.revision, page_id: cur.pageId, adopt_visual_containment: true, request_id: `web-auto-${Date.now()}`
          }),
        "Auto-layout applied.",
        true
      ),
    [runDocAtomic, api]
  );

  const handleClearPinsAutoLayout = useCallback(
    () =>
      runDocAtomic(
        (cur) =>
          api.autoLayoutAtomic(cur.docId, {
            expected_document_revision: cur.revision, page_id: cur.pageId, adopt_visual_containment: false, request_id: `web-clear-pins-${Date.now()}`
          }),
        "Cleared layout pins and re-ran auto-layout.",
        true
      ),
    [runDocAtomic, api]
  );

  const handleUpdateNode = useCallback(
    (id: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) =>
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateNodeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, id, changes),
        successMsg: `Saved changes to "${id}".`
      })),
    [enqueueTopologyMutation]
  );

  const handleUpdateContainer = useCallback(
    (id: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) =>
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateContainerTopologyPatch(cur.pageId, cur.revision, cur.topoFp, id, changes),
        successMsg: `Saved changes to "${id}".`
      })),
    [enqueueTopologyMutation]
  );

  const handleMoveNodeParent = useCallback(
    (nodeId: string, newParentId: string | null, pinPosition?: { x: number; y: number }) =>
      runDocAtomic(
        (cur) =>
          api.moveNodeParentAtomic(cur.docId, {
            expected_document_revision: cur.revision,
            page_id: cur.pageId,
            node_id: nodeId,
            new_parent_id: newParentId,
            ...(pinPosition ? { pin_position: { x: Math.round(pinPosition.x), y: Math.round(pinPosition.y) } } : {}),
            request_id: `web-move-${Date.now()}`
          }),
        newParentId ? `Moved "${nodeId}" into "${newParentId}".` : `Moved "${nodeId}" to root.`
      ),
    [runDocAtomic, api]
  );

  const handleDeleteElements = useCallback(
    (items: DeleteElementTarget[]) => {
      if (items.length === 0) return;
      void enqueueTopologyMutation((cur) => {
        const page = pickPage(cur.doc, cur.pageId);
        if (!page) return null;
        const payload = buildBatchDeleteElementsTopologyPatch(
          cur.pageId, cur.revision, cur.topoFp, items,
          page.topology?.containers ?? [], page.topology?.nodes ?? [], page.topology?.edges ?? [], true
        );
        const ops = payload.patch.operations;
        if (ops.length === 0) return null;
        const firstOp = ops[0];
        const successMsg = ops.length === 1 && "id" in firstOp
          ? `Deleted ${firstOp.op.replace("delete_", "")} "${firstOp.id}" (saved).`
          : `Deleted ${ops.length} elements (saved).`;
        return { payload, successMsg, onBeforeApply: () => setSelected(null) };
      });
    },
    [enqueueTopologyMutation, setSelected]
  );

  const handleDeleteElement = useCallback(
    (type: "node" | "container" | "edge", id: string) => handleDeleteElements([{ type, id }]),
    [handleDeleteElements]
  );

  const handleAlignSelected = useCallback(
    (selectedIds: string[], mode: AlignMode) =>
      withBusy(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !cur.layout) return;
        const { buildAlignLayoutPatch } = await import("../canvas/clipboardAlign");
        const payload = buildAlignLayoutPatch(cur.pageId, cur.revision, cur.fullFp, selectedIds, cur.layout, mode);
        if (!payload) return;
        try {
          await applyCommit(cur, await api.applyLayoutPatch(cur.docId, payload), `Aligned ${payload.patch.operations.length} elements (${mode}).`, { refresh: false });
        } catch (err) {
          if (!isRevisionConflictError(err)) void loadDocument(cur.docId);
          throw err;
        }
      }),
    [withBusy, latestDocRef, applyCommit, api, loadDocument]
  );

  const duplicateFromSnapshot = useCallback(
    (snapshot: CanvasClipboardSnapshot, pasteCount: number, crossPage = false) =>
      withBusy(async () => {
        const cur = latestDocRef.current;
        const page = pickPage(cur.doc, cur.pageId);
        if (!cur.docId || !cur.doc || !page) return;
        const {
          buildCrossPagePasteOps,
          buildDuplicatePinLayoutPatch,
          buildDuplicateTopologyAndPinOps,
          buildDuplicateTopologyPatch
        } = await import("../canvas/clipboardAlign");
        const plan = crossPage
          ? buildCrossPagePasteOps(snapshot, page, cur.revision, cur.fullFp, undefined, {
              targetTopoFp: cur.topoFp,
              offsetX: 40,
              offsetY: 40,
              pasteCount
            })
          : buildDuplicateTopologyAndPinOps(snapshot, page, { offsetX: 40, offsetY: 40, pasteCount });
        if (plan.topologyOperations.length === 0) return;
        try {
          const topoRes = await api.applyTopologyPatch(cur.docId, buildDuplicateTopologyPatch(cur.pageId, cur.revision, cur.topoFp, plan.topologyOperations));
          let finalDoc = topoRes.document, finalRev = topoRes.summary.document_revision, finalTopoFp = topoRes.topology_fingerprint, finalFullFp = topoRes.full_fingerprint, finalLayouts = topoRes.layouts;
          if (plan.pinOperations.length > 0) {
            const layoutRes = await api.applyLayoutPatch(cur.docId, buildDuplicatePinLayoutPatch(cur.pageId, finalRev, finalFullFp, plan.pinOperations));
            finalDoc = layoutRes.document; finalRev = layoutRes.summary.document_revision; finalTopoFp = layoutRes.topology_fingerprint; finalFullFp = layoutRes.full_fingerprint; finalLayouts = layoutRes.layouts;
          }
          commitDocState(cur.docId, finalDoc, finalRev, finalTopoFp, finalFullFp, pickLayout(finalLayouts, cur.pageId), { pageId: cur.pageId });
          if (plan.duplicatedIds.length === 1) setSelected(plan.duplicatedIds[0]);
          await refreshDocLists(cur.docId);
          showInfo(crossPage ? `Pasted ${plan.duplicatedIds.length} element(s) to page "${page.name}".` : `Duplicated ${plan.duplicatedIds.length} element(s).`);
        } catch (err) {
          if (!isRevisionConflictError(err)) void loadDocument(cur.docId);
          throw err;
        }
      }),
    [withBusy, api, latestDocRef, commitDocState, setSelected, refreshDocLists, loadDocument, showInfo]
  );

  const captureSnap = (ids: string[]) => {
    const cur = latestDocRef.current;
    return captureClipboardSnapshot(new Set(ids), pickPage(cur.doc, cur.pageId), cur.layout);
  };

  const handleCopySelected = useCallback(
    (selectedIds: string[]) => {
      const snap = captureSnap(selectedIds);
      if (!snap) return;
      const cur = latestDocRef.current;
      clipboardRef.current = snap;
      clipboardMetaRef.current = { docId: cur.docId, pageId: cur.pageId };
      pasteCountRef.current = 0;
      showInfo(`Copied ${snap.containers.length + snap.nodes.length} element(s).`);
    },
    [latestDocRef, showInfo]
  );

  const handlePasteClipboard = useCallback(() => {
    const snap = clipboardRef.current;
    const cur = latestDocRef.current;
    if (!snap || (clipboardMetaRef.current.docId && clipboardMetaRef.current.docId !== cur.docId)) {
      clipboardRef.current = null;
      return;
    }
    pasteCountRef.current += 1;
    const crossPage = Boolean(clipboardMetaRef.current.pageId && clipboardMetaRef.current.pageId !== cur.pageId);
    void duplicateFromSnapshot(snap, pasteCountRef.current, crossPage);
  }, [duplicateFromSnapshot, latestDocRef]);

  const handleDuplicateSelected = useCallback(
    (selectedIds: string[]) => {
      const snap = captureSnap(selectedIds);
      if (snap) void duplicateFromSnapshot(snap, 1, false);
    },
    [latestDocRef, duplicateFromSnapshot]
  );

  return {
    handlePinElements, handleAddCatalogService, handleQuickConnectService, handleAutoLayout,
    handleClearPinsAutoLayout, handleUpdateNode, handleUpdateContainer, handleMoveNodeParent,
    handleDeleteElement, handleDeleteElements, handleAlignSelected, handleCopySelected,
    handlePasteClipboard, handleDuplicateSelected,
    ...edgeMutations
  };
}
