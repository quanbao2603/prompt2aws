import { useCallback, type MutableRefObject } from "react";

import { ApiClientError } from "../api/client";
import type {
  ArchitectureDocument,
  EdgeChangesPayload,
  IntPoint,
  LayoutPatchRequestPayload,
  TopologyEdge,
  TopologyPatchRequestPayload
} from "../api/types";
import {
  buildConnectNodesTopologyPatch,
  buildDeleteElementTopologyPatch,
  buildSetEdgeRouteLayoutPatch,
  buildUpdateEdgeTopologyPatch
} from "../canvas/layoutAdapter";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface SelectedElement {
  type: "node" | "container" | "edge";
  id: string;
}

export type EnqueueLayoutMutation = (
  buildPayload: (cur: LatestDocSnapshot) => { payload: LayoutPatchRequestPayload; successMsg: string } | null
) => Promise<void>;

export type EnqueueTopologyMutation = (
  buildPayload: (cur: LatestDocSnapshot) => { payload: TopologyPatchRequestPayload; successMsg: string; onBeforeApply?: () => void } | null
) => Promise<void>;

export const pickPage = (doc: ArchitectureDocument | null, pageId: string) =>
  doc?.pages?.find((p) => p.id === pageId) ?? doc?.pages?.[0] ?? null;

export interface UseCanvasEdgeMutationsOptions {
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  setSelected: (sel: SelectedElement | null) => void;
  enqueueLayoutMutation: EnqueueLayoutMutation;
  enqueueTopologyMutation: EnqueueTopologyMutation;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

export function useCanvasEdgeMutations({
  setSelected,
  enqueueLayoutMutation,
  enqueueTopologyMutation,
  showInfo,
  showError
}: UseCanvasEdgeMutationsOptions) {
  const handleConnectNodes = useCallback(
    (sourceNodeId: string, targetNodeId: string) => {
      if (!sourceNodeId || !targetNodeId || sourceNodeId === targetNodeId) return;
      void enqueueTopologyMutation((cur) => {
        const page = pickPage(cur.doc, cur.pageId);
        const src = page?.topology?.nodes?.find((n) => n.id === sourceNodeId);
        const tgt = page?.topology?.nodes?.find((n) => n.id === targetNodeId);
        const edges = page?.topology?.edges ?? [];
        if (!src || !tgt) return null;
        if (edges.some((e) => e.from === sourceNodeId && e.to === targetNodeId)) {
          showInfo(`"${src.label}" is already connected to "${tgt.label}".`);
          return null;
        }
        return {
          payload: buildConnectNodesTopologyPatch(cur.pageId, cur.revision, cur.topoFp, sourceNodeId, targetNodeId, new Set(edges.map((e) => e.id))).payload,
          successMsg: `Connected "${src.label}" -> "${tgt.label}".`
        };
      });
    },
    [enqueueTopologyMutation, showInfo]
  );

  const handleSetEdgeWaypoints = useCallback(
    (edgeId: string, waypoints: IntPoint[]) =>
      enqueueLayoutMutation((cur) => {
        if (!cur.doc) return null;
        const page = pickPage(cur.doc, cur.pageId);
        return {
          payload: buildSetEdgeRouteLayoutPatch(cur.pageId, cur.revision, cur.fullFp, edgeId, waypoints, page?.layout_overrides?.edges?.[edgeId]),
          successMsg: waypoints.length === 0 ? `Reset route "${edgeId}".` : `Updated route for "${edgeId}".`
        };
      }),
    [enqueueLayoutMutation]
  );

  const applyEdgePatch = useCallback(
    (edgeId: string, resolveChanges: (edge: TopologyEdge) => EdgeChangesPayload, verb: string) => {
      void enqueueTopologyMutation((cur) => {
        const edges = pickPage(cur.doc, cur.pageId)?.topology?.edges ?? [];
        const edge = edges.find((e) => e.id === edgeId);
        if (!edge) return null;
        const changes = resolveChanges(edge);
        if (changes.from !== undefined || changes.to !== undefined) {
          const nextFrom = changes.from ?? edge.from;
          const nextTo = changes.to ?? edge.to;
          const nextRel = (changes.relation !== undefined ? changes.relation ?? "" : edge.relation ?? "").trim().toLowerCase();
          const dup = edges.find((o) => o.id !== edgeId && o.from === nextFrom && o.to === nextTo && (o.relation ?? "").trim().toLowerCase() === nextRel);
          if (dup) {
            showError(new ApiClientError(409, "APP_DUPLICATE_EDGE", `Duplicate edge "${dup.id}".`));
            return null;
          }
        }
        return {
          payload: buildUpdateEdgeTopologyPatch(cur.pageId, cur.revision, cur.topoFp, edgeId, changes),
          successMsg: `${verb} edge "${edgeId}".`
        };
      });
    },
    [enqueueTopologyMutation, showError]
  );

  const handleUpdateEdge = useCallback(
    (edgeId: string, changes: EdgeChangesPayload) => applyEdgePatch(edgeId, () => changes, "Updated"),
    [applyEdgePatch]
  );

  const handleReverseEdge = useCallback(
    (edgeId: string) => applyEdgePatch(edgeId, (e) => ({ from: e.to, to: e.from }), "Reversed"),
    [applyEdgePatch]
  );

  const handleDeleteEdge = useCallback(
    (edgeId: string) =>
      void enqueueTopologyMutation((cur) => ({
        payload: buildDeleteElementTopologyPatch(cur.pageId, cur.revision, cur.topoFp, "edge", edgeId, false),
        successMsg: `Deleted edge "${edgeId}".`,
        onBeforeApply: () => setSelected(null)
      })),
    [enqueueTopologyMutation, setSelected]
  );

  return { handleConnectNodes, handleSetEdgeWaypoints, handleUpdateEdge, handleReverseEdge, handleDeleteEdge };
}
