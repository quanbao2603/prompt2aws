/**
 * Pure semantic `TopologyPatch` builders for editing metadata, connecting nodes,
 * and cascade-aware deletion. Element/container creation & auto-layout use atomic
 * Rust backend commands (`addElementAtomic`, `autoLayoutAtomic`).
 */

import type {
  EdgeChangesPayload,
  TopologyContainer,
  TopologyEdge,
  TopologyNode,
  TopologyPatchRequestPayload
} from "../api/types";
import { hasAncestorInSet } from "./containerPresentation";

export interface DeleteElementTarget {
  type: "node" | "container" | "edge";
  id: string;
}

function makeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  summary: string,
  requestId: string,
  operations: TopologyPatchRequestPayload["patch"]["operations"]
): TopologyPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary,
      source: { actor: "canvas", request_id: requestId },
      operations
    }
  };
}

/** Builds a semantic `TopologyPatch` updating node label, subtitle, and/or parent container. */
export function buildUpdateNodeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  nodeId: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null },
  requestId = `web-upd-${Date.now()}`
): TopologyPatchRequestPayload {
  const operations: TopologyPatchRequestPayload["patch"]["operations"] = [];
  const metaChanges: { label?: string; subtitle?: string | null } = {};
  if (changes.label !== undefined) metaChanges.label = changes.label;
  if (changes.subtitle !== undefined) metaChanges.subtitle = changes.subtitle;
  if (Object.keys(metaChanges).length > 0) {
    operations.push({ op: "update_node", id: nodeId, changes: metaChanges });
  }
  if (changes.parent !== undefined) {
    operations.push({ op: "move_node_parent", id: nodeId, parent: changes.parent });
  }
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Update node ${nodeId}`,
    requestId,
    operations
  );
}

/** Builds a semantic `TopologyPatch` updating container label, subtitle, or parent container. */
export function buildUpdateContainerTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  containerId: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null },
  requestId = `web-upd-c-${Date.now()}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Update container ${containerId}`,
    requestId,
    [{ op: "update_container", id: containerId, changes }]
  );
}

/**
 * Builds a single atomic `TopologyPatch` deleting one or multiple nodes/containers/edges,
 * deduplicating descendants and attached edges already removed by cascade.
 */
export function buildBatchDeleteElementsTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  items: DeleteElementTarget[],
  pageContainers: TopologyContainer[],
  pageNodes: TopologyNode[],
  pageEdges: TopologyEdge[],
  cascade = true,
  requestId = `web-del-batch-${Date.now()}`
): TopologyPatchRequestPayload {
  const deletedContainerIds = new Set(
    items.filter((i) => i.type === "container").map((i) => i.id)
  );
  const containerParentById = new Map(pageContainers.map((c) => [c.id, c.parent ?? null]));
  const nodeParentById = new Map(pageNodes.map((n) => [n.id, n.parent ?? null]));

  const removedElementIds = new Set<string>(deletedContainerIds);
  for (const c of pageContainers) {
    if (hasAncestorInSet(c.parent, deletedContainerIds, containerParentById)) {
      removedElementIds.add(c.id);
    }
  }
  for (const item of items) {
    if (item.type === "node") removedElementIds.add(item.id);
  }
  for (const n of pageNodes) {
    if (hasAncestorInSet(n.parent, deletedContainerIds, containerParentById)) {
      removedElementIds.add(n.id);
    }
  }
  const edgeById = new Map(pageEdges.map((e) => [e.id, e]));

  const seen = new Set<string>();
  const operations: TopologyPatchRequestPayload["patch"]["operations"] = [];

  for (const item of items) {
    const key = `${item.type}:${item.id}`;
    if (seen.has(key)) continue;
    seen.add(key);

    if (item.type === "container") {
      if (hasAncestorInSet(containerParentById.get(item.id), deletedContainerIds, containerParentById)) {
        continue;
      }
      operations.push({ op: "delete_container", id: item.id, cascade });
    } else if (item.type === "node") {
      if (hasAncestorInSet(nodeParentById.get(item.id), deletedContainerIds, containerParentById)) {
        continue;
      }
      operations.push({ op: "delete_node", id: item.id, cascade });
    } else {
      const edge = edgeById.get(item.id);
      if (edge && (removedElementIds.has(edge.from) || removedElementIds.has(edge.to))) {
        continue;
      }
      operations.push({ op: "delete_edge", id: item.id });
    }
  }

  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    operations.length === 1
      ? `Delete ${items[0].type} ${items[0].id}`
      : `Delete ${operations.length} elements`,
    requestId,
    operations
  );
}

/** Builds a semantic `TopologyPatch` deleting a single node or container. */
export function buildDeleteElementTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  elementType: "node" | "container" | "edge",
  id: string,
  cascade = true,
  requestId = `web-del-${Date.now()}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Delete ${elementType} ${id}`,
    requestId,
    [
      elementType === "node"
        ? { op: "delete_node", id, cascade }
        : elementType === "container"
          ? { op: "delete_container", id, cascade }
          : { op: "delete_edge", id }
    ]
  );
}

/** Builds a semantic `TopologyPatch` connecting two existing nodes with a one-way edge. */
export function buildConnectNodesTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  sourceNodeId: string,
  targetNodeId: string,
  existingEdgeIds: ReadonlySet<string>,
  requestId = `web-conn-${Date.now()}`
): { payload: TopologyPatchRequestPayload; newEdgeId: string } {
  let idx = 1;
  let newEdgeId = `edge_${sourceNodeId}_${targetNodeId}`;
  while (existingEdgeIds.has(newEdgeId)) {
    idx += 1;
    newEdgeId = `edge_${sourceNodeId}_${targetNodeId}_${idx}`;
  }

  return {
    newEdgeId,
    payload: makeTopologyPatch(
      pageId,
      expectedRevision,
      baseTopologyFingerprint,
      `Connect ${sourceNodeId} -> ${targetNodeId}`,
      requestId,
      [
        {
          op: "add_edge",
          edge: { id: newEdgeId, from: sourceNodeId, to: targetNodeId, direction: "one_way" }
        }
      ]
    )
  };
}

export function findReverseDuplicateEdge(
  pageEdges: readonly TopologyEdge[],
  edge: Pick<TopologyEdge, "id" | "from" | "to" | "relation">
): TopologyEdge | null {
  const normRel = (edge.relation ?? "").trim().toLowerCase();
  return (
    pageEdges.find(
      (other) =>
        other.id !== edge.id &&
        other.from === edge.to &&
        other.to === edge.from &&
        (other.relation ?? "").trim().toLowerCase() === normRel
    ) ?? null
  );
}

/** Builds a semantic `TopologyPatch` updating edge label, direction, relation, style, or endpoints. */
export function buildUpdateEdgeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  edgeId: string,
  changes: EdgeChangesPayload,
  requestId = `web-upd-e-${Date.now()}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Update edge ${edgeId}`,
    requestId,
    [{ op: "update_edge", id: edgeId, changes }]
  );
}

/** Builds a semantic `TopologyPatch` atomically swapping an edge's `from` and `to` endpoints. */
export function buildReverseEdgeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  edge: Pick<TopologyEdge, "id" | "from" | "to">,
  requestId = `web-rev-e-${Date.now()}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Reverse edge ${edge.id}`,
    requestId,
    [{ op: "update_edge", id: edge.id, changes: { from: edge.to, to: edge.from } }]
  );
}
