import { useCallback } from "react";

import type { EdgeChangesPayload, EdgeRoutingStyleValue, IntPoint, TopologyEdge } from "../api/types";
import type { MutationExecCtx } from "./canvasMutationActions";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface SelectedElement {
  type: "node" | "container" | "edge" | "annotation";
  id: string;
}

export interface UseCanvasEdgeMutationsOptions {
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  getCtx: () => MutationExecCtx;
  withBusy: (fn: () => Promise<void>) => Promise<void>;
}

const loadActions = () => import("./canvasMutationActions");

export function useCanvasEdgeMutations({ latestDocRef, getCtx, withBusy }: UseCanvasEdgeMutationsOptions) {
  const runEdge = useCallback(
    <A extends unknown[]>(
      fn: (m: typeof import("./canvasMutationActions"), ctx: MutationExecCtx, snap: LatestDocSnapshot, ...a: A) => Promise<void>
    ) => (...a: A) => withBusy(async () => fn(await loadActions(), getCtx(), latestDocRef.current, ...a)),
    [withBusy, getCtx, latestDocRef]
  );

  const handleConnectNodes = useCallback(
    (sourceNodeId: string, targetNodeId: string) => {
      if (sourceNodeId && targetNodeId && sourceNodeId !== targetNodeId) {
        void runEdge((m, c, s) => m.execConnectNodes(c, s, sourceNodeId, targetNodeId))();
      }
    },
    [runEdge]
  );
  const handleSetEdgeWaypoints = useCallback(
    (edgeId: string, waypoints: IntPoint[]) => runEdge((m, c, s) => m.execSetEdgeWaypoints(c, s, edgeId, waypoints))(),
    [runEdge]
  );
  const handleUpdateEdgeRouting = useCallback(
    (edgeId: string, routingStyle: EdgeRoutingStyleValue | null) =>
      void runEdge((m, c, s) => m.execSetEdgeRoutingStyle(c, s, edgeId, routingStyle))(),
    [runEdge]
  );
  const handleUpdateEdge = useCallback(
    (edgeId: string, changes: EdgeChangesPayload) =>
      void runEdge((m, c, s) => m.execApplyEdgePatch(c, s, edgeId, () => changes, "Updated"))(),
    [runEdge]
  );
  const handleReverseEdge = useCallback(
    (edgeId: string) =>
      void runEdge((m, c, s) => m.execApplyEdgePatch(c, s, edgeId, (e: TopologyEdge) => ({ from: e.to, to: e.from }), "Reversed"))(),
    [runEdge]
  );
  const handleDeleteEdge = useCallback(
    (edgeId: string) => void runEdge((m, c, s) => m.execDeleteEdge(c, s, edgeId))(),
    [runEdge]
  );

  return { handleConnectNodes, handleSetEdgeWaypoints, handleUpdateEdgeRouting, handleUpdateEdge, handleReverseEdge, handleDeleteEdge };
}
