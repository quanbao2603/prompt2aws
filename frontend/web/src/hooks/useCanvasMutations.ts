/**
 * Serial CAS canvas write mutations using Rust atomic commands (`addElementAtomic`,
 * `autoLayoutAtomic`) and targeted pin-only `LayoutPatch` (`P0-8`).
 */

import { useCallback, useRef, type MutableRefObject } from "react";

import type { DocumentApiPort } from "../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  DocumentSummary,
  IntPoint,
  LayoutPatchRequestPayload,
  LayoutResult,
  TopologyPatchRequestPayload,
  VersionSummary
} from "../api/types";
import {
  buildAlignLayoutPatch,
  buildBatchDeleteElementsTopologyPatch,
  buildBatchPinLayoutPatch,
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildDuplicatePinLayoutPatch,
  buildDuplicateTopologyAndPinOps,
  buildDuplicateTopologyPatch,
  buildSetEdgeRouteLayoutPatch,
  buildUpdateContainerTopologyPatch,
  buildUpdateNodeTopologyPatch,
  captureClipboardSnapshot,
  computeDirectionalPosition,
  type AlignMode,
  type CanvasClipboardSnapshot,
  type DeleteElementTarget,
  type PinElementTarget,
  type QuickConnectDirection
} from "../canvas/layoutAdapter";
import type { CommitDocOptions, LatestDocSnapshot } from "./useWorkspaceDocs";

export interface SelectedElement {
  type: "node" | "container";
  id: string;
}

export interface UseCanvasMutationsOptions {
  api: DocumentApiPort;
  selected: SelectedElement | null;
  setSelected: (sel: SelectedElement | null) => void;
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  viewportCenterRef: MutableRefObject<(() => { x: number; y: number }) | null>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  commitDocState: (
    docId: string,
    doc: NonNullable<LatestDocSnapshot["doc"]>,
    rev: number,
    topoFp: string,
    fullFp: string,
    layout: LayoutResult | null,
    opts?: CommitDocOptions
  ) => void;
  setDocuments: React.Dispatch<React.SetStateAction<DocumentSummary[]>>;
  setVersions: React.Dispatch<React.SetStateAction<VersionSummary[]>>;
  refreshDocLists: (docId: string) => Promise<void>;
  loadDocument: (docId: string) => Promise<void>;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

function pickPage(doc: ArchitectureDocument | null, pageId: string) {
  return doc?.pages?.find((p) => p.id === pageId) ?? doc?.pages?.[0] ?? null;
}

function pickLayout(layouts: LayoutResult[], pageId: string): LayoutResult | null {
  return layouts.find((l) => l.page_id === pageId) ?? layouts[0] ?? null;
}

function computeViewportPinPosition(
  getCenter: (() => { x: number; y: number }) | null,
  layout: LayoutResult | null,
  elementType: "node" | "container"
): { x: number; y: number } | undefined {
  if (!getCenter) return undefined;
  const center = getCenter();
  const elemW = elementType === "node" ? 64 : 280;
  const elemH = elementType === "node" ? 64 : 180;
  let targetX = Math.round(center.x - elemW / 2);
  let targetY = Math.round(center.y - elemH / 2);
  const occupied =
    elementType === "node"
      ? Object.values(layout?.nodes ?? {}).map((n) => n.body_rect)
      : Object.values(layout?.containers ?? {}).map((c) => c.outer_rect);

  for (let attempt = 0; attempt < 8; attempt += 1) {
    if (!occupied.some((r) => Math.abs(r.x - targetX) < 22 && Math.abs(r.y - targetY) < 22)) break;
    targetX += 28;
    targetY += 28;
  }
  return { x: targetX, y: targetY };
}

export function useCanvasMutations(opts: UseCanvasMutationsOptions) {
  const {
    api,
    selected,
    setSelected,
    latestDocRef,
    viewportCenterRef,
    enqueueWrite,
    commitDocState,
    setDocuments,
    setVersions,
    refreshDocLists,
    loadDocument,
    setBusy,
    showInfo,
    showError
  } = opts;

  const clipboardRef = useRef<CanvasClipboardSnapshot | null>(null);
  const pasteCountRef = useRef(0);

  const enqueueLayoutMutation = useCallback(
    (
      buildPayload: (cur: LatestDocSnapshot) => {
        payload: LayoutPatchRequestPayload;
        successMsg: string;
      } | null
    ) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId) return;
        const built = buildPayload(cur);
        if (!built) return;
        setBusy(true);
        try {
          const res = await api.applyLayoutPatch(cur.docId, built.payload);
          commitDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            pickLayout(res.layouts, cur.pageId),
            { pageId: cur.pageId }
          );
          setDocuments((prev) => prev.map((d) => (d.id === res.summary.id ? res.summary : d)));
          setVersions(await api.listVersions(cur.docId));
          showInfo(built.successMsg);
        } catch (err) {
          showError(err);
          void loadDocument(cur.docId);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, setDocuments, setVersions, loadDocument, setBusy, showInfo, showError]
  );

  /** Pins ONLY the explicitly dragged/resized element(s) — zero implicit full-diagram anchors. */
  const handlePinElements = useCallback(
    (items: PinElementTarget[]) => {
      if (items.length === 0) return Promise.resolve();
      return enqueueLayoutMutation((cur) => ({
        payload: buildBatchPinLayoutPatch(
          cur.pageId,
          cur.revision,
          cur.fullFp,
          items,
          `drag-${Date.now()}`
        ),
        successMsg:
          items.length === 1
            ? `Saved position for "${items[0].id}" at (${Math.round(items[0].x)}, ${Math.round(items[0].y)}).`
            : `Saved positions for ${items.length} elements.`
      }));
    },
    [enqueueLayoutMutation]
  );

  const enqueueTopologyMutation = useCallback(
    (
      buildPayload: (cur: LatestDocSnapshot) => {
        payload: TopologyPatchRequestPayload;
        successMsg: string;
        onBeforeApply?: () => void;
      } | null
    ) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !cur.doc) return;
        const built = buildPayload(cur);
        if (!built) return;
        built.onBeforeApply?.();
        setBusy(true);
        try {
          const res = await api.applyTopologyPatch(cur.docId, built.payload);
          commitDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            pickLayout(res.layouts, cur.pageId),
            { pageId: cur.pageId }
          );
          await refreshDocLists(cur.docId);
          showInfo(built.successMsg);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleAddCatalogService = useCallback(
    (entry: CatalogIconEntry) => {
      const selectedContainerId = selected?.type === "container" ? selected.id : null;
      void enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId || !cur.doc) return;
        const isGroup = entry.kind.toLowerCase() === "group";
        const elementType = isGroup ? "container" : "node";
        setBusy(true);
        try {
          const res = await api.addElementAtomic(cur.docId, {
            expected_document_revision: cur.revision,
            page_id: cur.pageId,
            element_type: elementType,
            catalog_entry_id: entry.id,
            slug: entry.slug,
            label: entry.name,
            preferred_parent_id: isGroup ? selectedContainerId : null,
            pin_position:
              elementType === "node"
                ? computeViewportPinPosition(viewportCenterRef.current, cur.layout, "node")
                : undefined,
            request_id: `web-add-${Date.now()}`
          });
          commitDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            pickLayout(res.layouts, cur.pageId),
            { pageId: cur.pageId }
          );
          setSelected({ type: res.added_type, id: res.added_id });
          await refreshDocLists(cur.docId);
          if (res.added_type === "container") {
            const added = pickPage(res.document, cur.pageId)?.topology?.containers?.find(
              (c) => c.id === res.added_id
            );
            const parentSuffix = added?.parent ? ` inside "${added.parent}"` : "";
            showInfo(`Added AWS container "${entry.name}" (${added?.kind ?? "container"})${parentSuffix}.`);
          } else {
            showInfo(`Added AWS service "${entry.name}" via Rust atomic command.`);
          }
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, selected, setSelected, enqueueWrite, latestDocRef, viewportCenterRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleQuickConnectService = useCallback(
    (sourceNodeId: string, direction: QuickConnectDirection, entry: CatalogIconEntry) => {
      void enqueueWrite(async () => {
        const cur = latestDocRef.current;
        const sourceNode = pickPage(cur.doc, cur.pageId)?.topology?.nodes?.find(
          (n) => n.id === sourceNodeId
        );
        if (!cur.docId || !cur.doc || !sourceNode) return;
        const sourceRect = cur.layout?.nodes?.[sourceNodeId]?.body_rect ?? null;
        setBusy(true);
        try {
          const res = await api.addElementAtomic(cur.docId, {
            expected_document_revision: cur.revision,
            page_id: cur.pageId,
            element_type: "node",
            catalog_entry_id: entry.id,
            slug: entry.slug,
            label: entry.name,
            quick_connect_from: { source_node_id: sourceNodeId },
            pin_position: sourceRect ? computeDirectionalPosition(sourceRect, direction) : undefined,
            request_id: `web-qconn-${Date.now()}`
          });
          commitDocState(
            cur.docId,
            res.document,
            res.summary.document_revision,
            res.topology_fingerprint,
            res.full_fingerprint,
            pickLayout(res.layouts, cur.pageId),
            { pageId: cur.pageId }
          );
          setSelected({ type: "node", id: res.added_id });
          await refreshDocLists(cur.docId);
          showInfo(`Connected "${sourceNode.label}" -> "${entry.name}".`);
        } catch (err) {
          showError(err);
        } finally {
          setBusy(false);
        }
      });
    },
    [api, enqueueWrite, latestDocRef, commitDocState, setSelected, refreshDocLists, setBusy, showInfo, showError]
  );

  const handleAutoLayout = useCallback(() => {
    void enqueueWrite(async () => {
      const cur = latestDocRef.current;
      if (!cur.docId || !cur.doc) return;
      setBusy(true);
      try {
        const res = await api.autoLayoutAtomic(cur.docId, {
          expected_document_revision: cur.revision,
          page_id: cur.pageId,
          adopt_visual_containment: true,
          request_id: `web-auto-${Date.now()}`
        });
        commitDocState(
          cur.docId,
          res.document,
          res.summary.document_revision,
          res.topology_fingerprint,
          res.full_fingerprint,
          pickLayout(res.layouts, cur.pageId),
          { pageId: cur.pageId, fit: true }
        );
        await refreshDocLists(cur.docId);
        showInfo("Auto-layout applied — diagram standardized cleanly.");
      } catch (err) {
        showError(err);
      } finally {
        setBusy(false);
      }
    });
  }, [api, enqueueWrite, latestDocRef, commitDocState, refreshDocLists, setBusy, showInfo, showError]);

  const handleConnectNodes = useCallback(
    (sourceNodeId: string, targetNodeId: string) => {
      if (!sourceNodeId || !targetNodeId || sourceNodeId === targetNodeId) return;
      void enqueueTopologyMutation((cur) => {
        const page = pickPage(cur.doc, cur.pageId);
        if (!page) return null;
        const srcNode = page.topology?.nodes?.find((n) => n.id === sourceNodeId);
        const tgtNode = page.topology?.nodes?.find((n) => n.id === targetNodeId);
        const pageEdges = page.topology?.edges ?? [];
        if (!srcNode || !tgtNode) return null;
        if (pageEdges.some((e) => e.from === sourceNodeId && e.to === targetNodeId)) {
          showInfo(`"${srcNode.label}" is already connected to "${tgtNode.label}".`);
          return null;
        }
        const { payload } = buildConnectNodesTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          sourceNodeId,
          targetNodeId,
          new Set(pageEdges.map((e) => e.id))
        );
        return { payload, successMsg: `Connected "${srcNode.label}" -> "${tgtNode.label}".` };
      });
    },
    [enqueueTopologyMutation, showInfo]
  );

  const handleUpdateNode = useCallback(
    (nodeId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateNodeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, nodeId, changes),
        successMsg: `Saved changes to "${nodeId}".`
      }));
    },
    [enqueueTopologyMutation]
  );

  const handleUpdateContainer = useCallback(
    (containerId: string, changes: { label?: string; subtitle?: string | null; parent?: string | null }) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildUpdateContainerTopologyPatch(cur.pageId, cur.revision, cur.topoFp, containerId, changes),
        successMsg: `Saved changes to "${containerId}".`
      }));
    },
    [enqueueTopologyMutation]
  );

  const handleDeleteElement = useCallback(
    (type: "node" | "container", id: string) => {
      void enqueueTopologyMutation((cur) => ({
        payload: buildDeleteElementTopologyPatch(cur.pageId, cur.revision, cur.topoFp, type, id, true),
        successMsg: `Deleted ${type} "${id}".`,
        onBeforeApply: () => setSelected(null)
      }));
    },
    [enqueueTopologyMutation, setSelected]
  );

  const handleDeleteElements = useCallback(
    (items: DeleteElementTarget[]) => {
      if (items.length === 0) return;
      void enqueueTopologyMutation((cur) => {
        const page = pickPage(cur.doc, cur.pageId);
        if (!page) return null;
        const payload = buildBatchDeleteElementsTopologyPatch(
          cur.pageId,
          cur.revision,
          cur.topoFp,
          items,
          page.topology?.containers ?? [],
          page.topology?.nodes ?? [],
          page.topology?.edges ?? [],
          true
        );
        const ops = payload.patch.operations;
        if (ops.length === 0) return null;
        const firstOp = ops[0];
        const successMsg =
          ops.length === 1 && "id" in firstOp
            ? `Deleted ${firstOp.op.replace("delete_", "")} "${firstOp.id}" (saved).`
            : `Deleted ${ops.length} elements (saved).`;
        return { payload, successMsg, onBeforeApply: () => setSelected(null) };
      });
    },
    [enqueueTopologyMutation, setSelected]
  );

  const handleSetEdgeWaypoints = useCallback(
    (edgeId: string, waypoints: IntPoint[]) =>
      enqueueLayoutMutation((cur) => {
        if (!cur.doc) return null;
        const page = pickPage(cur.doc, cur.pageId);
        return {
          payload: buildSetEdgeRouteLayoutPatch(
            cur.pageId,
            cur.revision,
            cur.fullFp,
            edgeId,
            waypoints,
            page?.layout_overrides?.edges?.[edgeId]
          ),
          successMsg:
            waypoints.length === 0
              ? `Restored automatic routing for "${edgeId}".`
              : `Updated route for "${edgeId}".`
        };
      }),
    [enqueueLayoutMutation]
  );

  const handleAlignSelected = useCallback(
    (selectedIds: string[], mode: AlignMode) =>
      enqueueLayoutMutation((cur) => {
        if (!cur.layout) return null;
        const payload = buildAlignLayoutPatch(
          cur.pageId,
          cur.revision,
          cur.fullFp,
          selectedIds,
          cur.layout,
          mode
        );
        return payload
          ? { payload, successMsg: `Aligned ${payload.patch.operations.length} elements (${mode}).` }
          : null;
      }),
    [enqueueLayoutMutation]
  );

  const duplicateFromSnapshot = useCallback(
    (snapshot: CanvasClipboardSnapshot, pasteCount: number) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        const page = pickPage(cur.doc, cur.pageId);
        if (!cur.docId || !cur.doc || !page) return;
        const plan = buildDuplicateTopologyAndPinOps(snapshot, page, {
          offsetX: 40,
          offsetY: 40,
          pasteCount
        });
        if (plan.topologyOperations.length === 0) return;
        setBusy(true);
        try {
          const topoRes = await api.applyTopologyPatch(
            cur.docId,
            buildDuplicateTopologyPatch(cur.pageId, cur.revision, cur.topoFp, plan.topologyOperations)
          );
          let finalDoc = topoRes.document;
          let finalRev = topoRes.summary.document_revision;
          let finalTopoFp = topoRes.topology_fingerprint;
          let finalFullFp = topoRes.full_fingerprint;
          let finalLayouts = topoRes.layouts;

          if (plan.pinOperations.length > 0) {
            const layoutRes = await api.applyLayoutPatch(
              cur.docId,
              buildDuplicatePinLayoutPatch(cur.pageId, finalRev, finalFullFp, plan.pinOperations)
            );
            finalDoc = layoutRes.document;
            finalRev = layoutRes.summary.document_revision;
            finalTopoFp = layoutRes.topology_fingerprint;
            finalFullFp = layoutRes.full_fingerprint;
            finalLayouts = layoutRes.layouts;
          }

          commitDocState(
            cur.docId,
            finalDoc,
            finalRev,
            finalTopoFp,
            finalFullFp,
            pickLayout(finalLayouts, cur.pageId),
            { pageId: cur.pageId }
          );
          if (plan.duplicatedIds.length === 1) {
            setSelected(plan.duplicatedIds[0]);
          }
          await refreshDocLists(cur.docId);
          showInfo(`Duplicated ${plan.duplicatedIds.length} element(s).`);
        } catch (err) {
          showError(err);
          void loadDocument(cur.docId);
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, commitDocState, setSelected, refreshDocLists, loadDocument, setBusy, showInfo, showError]
  );

  const handleCopySelected = useCallback(
    (selectedIds: string[]) => {
      const cur = latestDocRef.current;
      const page = pickPage(cur.doc, cur.pageId);
      const snap = captureClipboardSnapshot(new Set(selectedIds), page, cur.layout);
      if (!snap) return;
      clipboardRef.current = snap;
      pasteCountRef.current = 0;
      const count = snap.containers.length + snap.nodes.length;
      showInfo(`Copied ${count} element(s) to memory.`);
    },
    [latestDocRef, showInfo]
  );

  const handlePasteClipboard = useCallback(() => {
    const snap = clipboardRef.current;
    if (!snap) return;
    pasteCountRef.current += 1;
    void duplicateFromSnapshot(snap, pasteCountRef.current);
  }, [duplicateFromSnapshot]);

  const handleDuplicateSelected = useCallback(
    (selectedIds: string[]) => {
      const cur = latestDocRef.current;
      const page = pickPage(cur.doc, cur.pageId);
      const snap = captureClipboardSnapshot(new Set(selectedIds), page, cur.layout);
      if (!snap) return;
      void duplicateFromSnapshot(snap, 1);
    },
    [latestDocRef, duplicateFromSnapshot]
  );

  return {
    handlePinElements,
    handleAddCatalogService,
    handleQuickConnectService,
    handleAutoLayout,
    handleConnectNodes,
    handleUpdateNode,
    handleUpdateContainer,
    handleDeleteElement,
    handleDeleteElements,
    handleSetEdgeWaypoints,
    handleAlignSelected,
    handleCopySelected,
    handlePasteClipboard,
    handleDuplicateSelected
  };
}
