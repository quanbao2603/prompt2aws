/**
 * Pure semantic `TopologyPatch` builders for editing metadata, connecting nodes,
 * and cascade-aware deletion. Element/container creation & auto-layout use atomic
 * Rust backend commands (`addElementAtomic`, `autoLayoutAtomic`).
 */

import type {
  AnnotationKind,
  EdgeChangesPayload,
  TopologyAnnotation,
  TopologyContainer,
  TopologyEdge,
  TopologyNode,
  TopologyPatchRequestPayload
} from "../../api/types";
export function collectDescendantContainerIds(
  rootId: string,
  containers: readonly TopologyContainer[]
): Set<string> {
  const result = new Set<string>([rootId]);
  let added = true;
  while (added) {
    added = false;
    for (const c of containers) {
      if (c.parent && result.has(c.parent) && !result.has(c.id)) {
        result.add(c.id);
        added = true;
      }
    }
  }
  return result;
}

export function hasAncestorInSet(
  startParentId: string | null | undefined,
  targetIds: ReadonlySet<string>,
  parentById: ReadonlyMap<string, string | null>
): boolean {
  const visited = new Set<string>();
  let cur = startParentId ?? null;
  while (cur && !visited.has(cur)) {
    if (targetIds.has(cur)) return true;
    visited.add(cur);
    cur = parentById.get(cur) ?? null;
  }
  return false;
}

export interface DeleteElementTarget {
  type: "node" | "container" | "edge" | "annotation";
  id: string;
}

export function makeTopologyPatch(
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

const rid = (p: string) => `${p}-${Date.now()}`;

/** Builds a semantic `TopologyPatch` updating node label, subtitle, metadata, and/or parent container. */
export function buildUpdateNodeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  nodeId: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> },
  requestId = rid("web-upd")
): TopologyPatchRequestPayload {
  const operations: TopologyPatchRequestPayload["patch"]["operations"] = [];
  const metaChanges: { label?: string; subtitle?: string | null; metadata?: Record<string, unknown> } = {};
  if (changes.label !== undefined) metaChanges.label = changes.label;
  if (changes.subtitle !== undefined) metaChanges.subtitle = changes.subtitle;
  if (changes.metadata !== undefined) metaChanges.metadata = changes.metadata;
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

/** Builds a semantic `TopologyPatch` updating container label, subtitle, metadata, or parent container. */
export function buildUpdateContainerTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  containerId: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null; metadata?: Record<string, unknown> },
  requestId = rid("web-upd-c")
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
  requestId = rid("web-del-batch")
): TopologyPatchRequestPayload {
  const cParent = new Map(pageContainers.map((c) => [c.id, c.parent ?? null]));
  const nParent = new Map(pageNodes.map((n) => [n.id, n.parent ?? null]));
  const delC = new Set(items.filter((i) => i.type === "container").map((i) => i.id));
  const rm = new Set<string>(delC);
  for (const c of pageContainers) if (hasAncestorInSet(c.parent, delC, cParent)) rm.add(c.id);
  for (const item of items) if (item.type === "node") rm.add(item.id);
  for (const n of pageNodes) if (hasAncestorInSet(n.parent, delC, cParent)) rm.add(n.id);
  const edgeById = new Map(pageEdges.map((e) => [e.id, e]));
  const seen = new Set<string>(), ops: TopologyPatchRequestPayload["patch"]["operations"] = [];

  for (const item of items) {
    const key = `${item.type}:${item.id}`;
    if (seen.has(key)) continue;
    seen.add(key);
    if (item.type === "edge") {
      const e = edgeById.get(item.id);
      if (!e || (!rm.has(e.from) && !rm.has(e.to))) ops.push({ op: "delete_edge", id: item.id });
    } else if (item.type === "annotation") {
      ops.push({ op: "delete_annotation", id: item.id });
    } else if (!hasAncestorInSet((item.type === "container" ? cParent : nParent).get(item.id), delC, cParent)) {
      ops.push({ op: item.type === "container" ? "delete_container" : "delete_node", id: item.id, cascade });
    }
  }

  return makeTopologyPatch(
    pageId, expectedRevision, baseTopologyFingerprint,
    ops.length === 1 ? `Delete ${items[0].type} ${items[0].id}` : `Delete ${ops.length} elements`,
    requestId, ops
  );
}

/** Builds a semantic `TopologyPatch` deleting a single node, container, edge, or annotation. */
export function buildDeleteElementTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  elementType: "node" | "container" | "edge" | "annotation",
  id: string,
  cascade = true,
  requestId = rid("web-del")
): TopologyPatchRequestPayload {
  const op = `delete_${elementType}` as "delete_node" | "delete_container" | "delete_annotation" | "delete_edge";
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Delete ${elementType} ${id}`,
    requestId,
    [elementType === "node" || elementType === "container" ? { op, id, cascade } : { op: op as "delete_edge" | "delete_annotation", id }]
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
  requestId = rid("web-conn")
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
  requestId = rid("web-upd-e"),
  summary = `Update edge ${edgeId}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(pageId, expectedRevision, baseTopologyFingerprint, summary, requestId, [
    { op: "update_edge", id: edgeId, changes }
  ]);
}

export function buildReverseEdgeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  edge: Pick<TopologyEdge, "id" | "from" | "to">,
  requestId = rid("web-rev-e")
): TopologyPatchRequestPayload {
  return buildUpdateEdgeTopologyPatch(
    pageId, expectedRevision, baseTopologyFingerprint, edge.id,
    { from: edge.to, to: edge.from }, requestId, `Reverse edge ${edge.id}`
  );
}

export function buildAddAnnotationTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  annotation: TopologyAnnotation,
  requestId = rid("web-add-ann")
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId, expectedRevision, baseTopologyFingerprint,
    `Add ${annotation.kind} ${annotation.id}`, requestId,
    [{ op: "add_annotation", annotation }]
  );
}

export function buildUpdateAnnotationTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  annotationId: string,
  changes: { kind?: AnnotationKind; text?: string; attach_to?: string | null; parent?: string | null },
  requestId = rid("web-upd-ann")
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId, expectedRevision, baseTopologyFingerprint,
    `Update annotation ${annotationId}`, requestId,
    [{ op: "update_annotation", id: annotationId, changes }]
  );
}
