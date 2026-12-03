/**
 * Pure deterministic adapter converting Rust `LayoutResult` + `ArchitectureDocument`
 * into `@xyflow/react` nodes & edges AND building canonical `LayoutPatch` / `TopologyPatch`
 * commands (`AGENTS.md` §5).
 *
 * Invariants:
 * - Zero JS auto-layout (NEVER imports dagre/elkjs or recalculates positions).
 * - Preserves exact Rust `outer_rect` / `body_rect` / `EdgeRoute.points`.
 */

import type { Edge as RfEdge, Node as RfNode } from "@xyflow/react";

import type {
  ArchitectureDocument,
  CatalogIconEntry,
  IntPoint,
  IntRect,
  LayoutPatchRequestPayload,
  LayoutResult,
  TopologyContainer,
  TopologyEdge,
  TopologyNode,
  TopologyPatchRequestPayload
} from "../api/types";

export interface AwsContainerNodeData extends Record<string, unknown> {
  kind: string;
  label: string;
  subtitle?: string | null;
  parent?: string | null;
  pinned: boolean;
  headerHeight: number;
  width: number;
  height: number;
  depth: number;
}

export interface AwsServiceNodeData extends Record<string, unknown> {
  kind: string;
  label: string;
  subtitle?: string | null;
  slug: string;
  parent?: string | null;
  pinned: boolean;
  bottleneck: boolean;
  iconAsset?: string | null;
  labelLines: string[];
  width: number;
  height: number;
}

export interface OrthogonalRustEdgeData extends Record<string, unknown> {
  points: IntPoint[];
  label?: string | null;
  labelRect?: IntRect | null;
  relation?: string | null;
  style?: string | null;
  direction?: string;
}

export interface LayoutToFlowOptions {
  bottleneckNodeIds?: ReadonlySet<string>;
  iconAssetBySlug?: Readonly<Record<string, string>>;
}

function computeContainerDepth(
  id: string,
  byId: ReadonlyMap<string, TopologyContainer>,
  seen = new Set<string>()
): number {
  if (seen.has(id)) return 0;
  seen.add(id);
  const c = byId.get(id);
  if (!c?.parent || !byId.has(c.parent)) return 0;
  return 1 + computeContainerDepth(c.parent, byId, seen);
}

/**
 * Deterministically maps a Rust `LayoutResult` + canonical `ArchitectureDocument` page
 * to React Flow nodes & edges without altering any Rust coordinates or edge waypoints.
 */
export function layoutResultToReactFlow(
  doc: ArchitectureDocument | null,
  layout: LayoutResult | null,
  options?: LayoutToFlowOptions
): { nodes: RfNode[]; edges: RfEdge[] } {
  if (!layout) {
    return { nodes: [], edges: [] };
  }

  const page =
    doc?.pages.find((p) => p.id === layout.page_id) ?? doc?.pages[0] ?? null;

  const containerMap = new Map<string, TopologyContainer>();
  for (const c of page?.topology.containers ?? []) {
    containerMap.set(c.id, c);
  }
  const nodeMap = new Map<string, TopologyNode>();
  for (const n of page?.topology.nodes ?? []) {
    nodeMap.set(n.id, n);
  }
  const edgeMap = new Map<string, TopologyEdge>();
  for (const e of page?.topology.edges ?? []) {
    edgeMap.set(e.id, e);
  }

  const pinnedContainers = new Set(Object.keys(page?.layout_overrides?.containers ?? {}));
  const pinnedNodes = new Set(Object.keys(page?.layout_overrides?.nodes ?? {}));
  const bottlenecks = options?.bottleneckNodeIds ?? new Set<string>();

  // 1. Containers sorted deterministically by (depth ASC, id ASC) so children always render above parents.
  const containerEntries = Object.entries(layout.containers)
    .map(([id, geom]) => ({
      id,
      geom,
      depth: computeContainerDepth(id, containerMap)
    }))
    .sort((a, b) => a.depth - b.depth || a.id.localeCompare(b.id));

  const rfNodes: RfNode[] = [];

  for (const { id, geom, depth } of containerEntries) {
    const meta = containerMap.get(id);
    const data: AwsContainerNodeData = {
      kind: meta?.kind ?? "generic_group",
      label: meta?.label ?? id,
      subtitle: meta?.subtitle ?? null,
      parent: meta?.parent ?? null,
      pinned: pinnedContainers.has(id),
      headerHeight: geom.header_rect.h,
      width: geom.outer_rect.w,
      height: geom.outer_rect.h,
      depth
    };
    rfNodes.push({
      id,
      type: "awsContainer",
      position: { x: geom.outer_rect.x, y: geom.outer_rect.y },
      width: geom.outer_rect.w,
      height: geom.outer_rect.h,
      zIndex: 1 + depth,
      draggable: true,
      selectable: true,
      style: {
        width: geom.outer_rect.w,
        height: geom.outer_rect.h
      },
      data
    });
  }

  // 2. Service nodes sorted deterministically by id ASC, always placed above containers.
  const nodeEntries = Object.entries(layout.nodes).sort(([a], [b]) => a.localeCompare(b));
  for (const [id, geom] of nodeEntries) {
    const meta = nodeMap.get(id);
    const slug = meta?.catalog_ref?.slug ?? meta?.icon_ref?.slug ?? meta?.kind ?? "service";
    const iconAsset =
      meta?.icon_ref?.asset ?? options?.iconAssetBySlug?.[slug.toLowerCase()] ?? null;
    const data: AwsServiceNodeData = {
      kind: meta?.kind ?? "aws_service",
      label: meta?.label ?? (geom.label_lines.join(" ") || id),
      subtitle: meta?.subtitle ?? null,
      slug,
      parent: meta?.parent ?? null,
      pinned: pinnedNodes.has(id),
      bottleneck: bottlenecks.has(id),
      iconAsset,
      labelLines: geom.label_lines,
      width: geom.body_rect.w,
      height: geom.body_rect.h
    };
    rfNodes.push({
      id,
      type: "awsService",
      position: { x: geom.body_rect.x, y: geom.body_rect.y },
      width: geom.body_rect.w,
      height: geom.body_rect.h,
      zIndex: 100,
      draggable: true,
      selectable: true,
      style: {
        width: geom.body_rect.w,
        height: geom.body_rect.h
      },
      data
    });
  }

  // 3. Edges preserving exact Rust orthogonal waypoints (`EdgeRoute.points`).
  const edgeEntries = Object.entries(layout.edges).sort(([a], [b]) => a.localeCompare(b));
  const rfEdges: RfEdge[] = [];
  for (const [id, route] of edgeEntries) {
    const meta = edgeMap.get(id);
    if (!meta) continue;
    const data: OrthogonalRustEdgeData = {
      points: route.points,
      label: meta.label ?? null,
      labelRect: route.label_rect ?? null,
      relation: meta.relation ?? null,
      style: meta.style ?? null,
      direction: meta.direction ?? "forward"
    };
    rfEdges.push({
      id,
      source: meta.from,
      target: meta.to,
      type: "orthogonalRust",
      zIndex: 150,
      data
    });
  }

  return { nodes: rfNodes, edges: rfEdges };
}

/** Builds a pure `LayoutPatch` to pin a dragged node (never mutates topology). */
export function buildPinNodeLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  nodeId: string,
  x: number,
  y: number,
  requestId: string
): LayoutPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "pin_node",
          id: nodeId,
          position: { x: Math.round(x), y: Math.round(y) }
        }
      ]
    }
  };
}

/** Builds a pure `LayoutPatch` to pin a dragged container. */
export function buildPinContainerLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  containerId: string,
  x: number,
  y: number,
  requestId: string
): LayoutPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "pin_container",
          id: containerId,
          position: { x: Math.round(x), y: Math.round(y) }
        }
      ]
    }
  };
}

/** Builds a pure `LayoutPatch` to remove a manual pin so Rust auto-layout manages it again. */
export function buildUnpinLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  elementType: "node" | "container",
  id: string,
  requestId: string
): LayoutPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: elementType === "node" ? "unpin_node" : "unpin_container",
          id
        }
      ]
    }
  };
}

/** Builds a semantic `TopologyPatch` adding an AWS Catalog service node to the page. */
export function buildAddCatalogNodeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  entry: CatalogIconEntry,
  existingNodeIds: ReadonlySet<string>,
  parentContainerId?: string | null,
  requestId = `web-add-${Date.now()}`
): TopologyPatchRequestPayload {
  const baseSlug = entry.slug.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_|_$/g, "") || "aws_node";
  let candidate = `${baseSlug}_1`;
  let idx = 1;
  while (existingNodeIds.has(candidate)) {
    idx += 1;
    candidate = `${baseSlug}_${idx}`;
  }

  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Add ${entry.name} (${candidate})`,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "add_node",
          node: {
            id: candidate,
            kind: "service",
            label: entry.name,
            ...(parentContainerId ? { parent: parentContainerId } : {}),
            catalog_ref: {
              catalog_id: "aws-official",
              entry_id: entry.id,
              kind: entry.kind || "service",
              slug: entry.slug
            }
          }
        }
      ]
    }
  };
}

/** Builds a semantic `TopologyPatch` updating node label, subtitle, or parent container. */
export function buildUpdateNodeTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  nodeId: string,
  changes: { label?: string; subtitle?: string | null; parent?: string | null },
  requestId = `web-upd-${Date.now()}`
): TopologyPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Update node ${nodeId}`,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "update_node",
          id: nodeId,
          changes
        }
      ]
    }
  };
}

/** Builds a semantic `TopologyPatch` updating container label or subtitle. */
export function buildUpdateContainerTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  containerId: string,
  changes: { label?: string; subtitle?: string | null },
  requestId = `web-upd-c-${Date.now()}`
): TopologyPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Update container ${containerId}`,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        {
          op: "update_container",
          id: containerId,
          changes
        }
      ]
    }
  };
}

/** Builds a semantic `TopologyPatch` deleting a node or container (with cascade option). */
export function buildDeleteElementTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  elementType: "node" | "container",
  id: string,
  cascade = true,
  requestId = `web-del-${Date.now()}`
): TopologyPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Delete ${elementType} ${id}`,
      source: { actor: "canvas", request_id: requestId },
      operations: [
        elementType === "node"
          ? { op: "delete_node", id, cascade }
          : { op: "delete_container", id, cascade }
      ]
    }
  };
}
