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
  iconAsset?: string | null;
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

function resolveContainerGroupAsset(kind: string): string | null {
  const k = kind.toLowerCase();
  if (k.includes("aws_cloud") || k === "cloud") return "icons/groups/aws-cloud-logo_dark.svg";
  if (k.includes("vpc")) return "icons/groups/virtual-private-cloud-vpc.svg";
  if (k.includes("private_subnet")) return "icons/groups/private-subnet.svg";
  if (k.includes("public_subnet")) return "icons/groups/public-subnet.svg";
  if (k.includes("region")) return "icons/groups/region.svg";
  if (k.includes("auto_scaling")) return "icons/groups/auto-scaling-group.svg";
  if (k.includes("account")) return "icons/groups/aws-account.svg";
  return null;
}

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
    const kind = meta?.kind ?? "generic_group";
    const data: AwsContainerNodeData = {
      kind,
      label: meta?.label ?? id,
      subtitle: meta?.subtitle ?? null,
      parent: meta?.parent ?? null,
      pinned: pinnedContainers.has(id),
      iconAsset: meta?.icon_ref?.asset ?? resolveContainerGroupAsset(kind),
      headerHeight: geom.header_rect.h,
      width: geom.outer_rect.w,
      height: geom.outer_rect.h,
      depth
    };
    rfNodes.push({
      id,
      type: "awsContainer",
      dragHandle: ".p2a-container-drag-handle",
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
      meta?.catalog_ref?.asset ??
      meta?.icon_ref?.asset ??
      options?.iconAssetBySlug?.[slug.toLowerCase()] ??
      (meta?.catalog_ref?.entry_id
        ? options?.iconAssetBySlug?.[meta.catalog_ref.entry_id.toLowerCase()]
        : null) ??
      null;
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

export interface PinElementTarget {
  type: "node" | "container";
  id: string;
  x: number;
  y: number;
}

/** Builds a single pure `LayoutPatch` pinning one or multiple dragged nodes/containers (never mutates topology). */
export function buildBatchPinLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  items: PinElementTarget[],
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
      operations: items.map((item) => ({
        op: item.type === "node" ? "pin_node" : "pin_container",
        id: item.id,
        position: { x: Math.round(item.x), y: Math.round(item.y) }
      }))
    }
  };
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

/** Maps an AWS Catalog group entry slug/name to a canonical `p2a-schema` `ContainerKind`. */
export function mapGroupSlugToContainerKind(slug: string): string {
  const s = slug.toLowerCase();
  if (s.includes("aws-cloud") || s === "aws_cloud") return "aws_cloud";
  if (s.includes("aws-account") || s === "aws_account") return "aws_account";
  if (s === "region" || s.includes("aws-region")) return "region";
  if (s.includes("vpc") || s === "virtual-private-cloud-vpc") return "vpc";
  if (s.includes("availability-zone") || s === "availability_zone" || s === "az") {
    return "availability_zone";
  }
  if (s.includes("public-subnet") || s === "public_subnet") return "public_subnet";
  if (s.includes("private-subnet") || s === "private_subnet") return "private_subnet";
  if (s.includes("security-group") || s === "security_group") return "security_group";
  if (s.includes("auto-scaling") || s === "auto_scaling_group") return "auto_scaling_group";
  if (s.includes("corporate-data-center") || s.includes("on-premises") || s === "on_premises") {
    return "on_premises";
  }
  return "component_group";
}

/**
 * Picks a valid parent container ID matching `p2a-validator` AWS container hierarchy rules:
 * prefers the currently selected container if valid, otherwise picks the first valid existing container.
 */
export function resolveValidParentForContainer(
  kind: string,
  containers: TopologyContainer[],
  selectedContainerId?: string | null
): { parentId: string | null; error?: string } {
  const allowedByKind: Record<string, string[] | null> = {
    aws_cloud: ["root"],
    aws_account: ["root", "aws_cloud"],
    region: ["root", "aws_cloud", "aws_account"],
    vpc: ["root", "aws_cloud", "aws_account", "region"],
    availability_zone: ["region", "vpc"],
    public_subnet: ["vpc", "availability_zone"],
    private_subnet: ["vpc", "availability_zone"],
    security_group: ["vpc", "availability_zone", "public_subnet", "private_subnet"],
    auto_scaling_group: ["vpc", "availability_zone", "public_subnet", "private_subnet"],
    on_premises: ["root"],
    external_zone: ["root"],
    component_group: null
  };

  const allowed = allowedByKind[kind] ?? null;
  const selectedContainer = selectedContainerId
    ? containers.find((c) => c.id === selectedContainerId) ?? null
    : null;

  if (allowed === null) {
    return { parentId: selectedContainer?.id ?? containers[0]?.id ?? null };
  }
  if (selectedContainer && allowed.includes(selectedContainer.kind)) {
    return { parentId: selectedContainer.id };
  }
  // Prefer placing inside an existing allowed container when available (e.g., VPC inside AWS Cloud, Subnet inside VPC).
  for (const preferredKind of allowed) {
    if (preferredKind === "root") continue;
    const hit = containers.find((c) => c.kind === preferredKind);
    if (hit) return { parentId: hit.id };
  }
  if (allowed.includes("root")) {
    return { parentId: null };
  }
  return {
    parentId: null,
    error: `Container "${kind}" requires an existing parent of type: ${allowed.join(" or ")}. Add a VPC / Region first.`
  };
}

/** Builds a semantic `TopologyPatch` adding an AWS boundary/group Container (`op: "add_container"`). */
export function buildAddContainerTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  entry: CatalogIconEntry,
  existingContainerIds: ReadonlySet<string>,
  parentContainerId: string | null,
  requestId = `web-add-c-${Date.now()}`
): { payload: TopologyPatchRequestPayload; containerId: string; containerKind: string } {
  const containerKind = mapGroupSlugToContainerKind(entry.slug);
  let candidate = `${containerKind}_1`;
  let idx = 1;
  while (existingContainerIds.has(candidate)) {
    idx += 1;
    candidate = `${containerKind}_${idx}`;
  }

  return {
    containerId: candidate,
    containerKind,
    payload: {
      expected_document_revision: expectedRevision,
      patch: {
        patch_kind: "topology",
        patch_version: 1,
        target_page_id: pageId,
        base_topology_fingerprint: baseTopologyFingerprint,
        summary: `Add ${entry.name} container (${candidate})`,
        source: { actor: "canvas", request_id: requestId },
        operations: [
          {
            op: "add_container",
            container: {
              id: candidate,
              kind: containerKind,
              label: entry.name,
              ...(parentContainerId ? { parent: parentContainerId } : {})
            }
          }
        ]
      }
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
              catalog_id: "aws-icons",
              entry_id: entry.id,
              kind: entry.kind || "service",
              slug: entry.slug,
              ...(entry.asset ? { asset: entry.asset } : {})
            }
          }
        }
      ]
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
    operations.push({
      op: "update_node",
      id: nodeId,
      changes: metaChanges
    });
  }
  if (changes.parent !== undefined) {
    operations.push({
      op: "move_node_parent",
      id: nodeId,
      parent: changes.parent
    });
  }

  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Update node ${nodeId}`,
      source: { actor: "canvas", request_id: requestId },
      operations
    }
  };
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

export interface DeleteElementTarget {
  type: "node" | "container" | "edge";
  id: string;
}

/**
 * Builds a single atomic `TopologyPatch` deleting one or multiple nodes/containers/edges
 * (deduplicating children/edges already removed by cascade).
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

  const hasDeletedAncestor = (parentId: string | null | undefined): boolean => {
    const visited = new Set<string>();
    let cur = parentId ?? null;
    while (cur && !visited.has(cur)) {
      if (deletedContainerIds.has(cur)) return true;
      visited.add(cur);
      cur = containerParentById.get(cur) ?? null;
    }
    return false;
  };

  // Track every node/container that will be removed (directly or via container cascade)
  // so attached edges don't emit redundant `delete_edge` ops after cascade deletes them.
  const removedElementIds = new Set<string>(deletedContainerIds);
  for (const c of pageContainers) {
    if (hasDeletedAncestor(c.parent)) removedElementIds.add(c.id);
  }
  for (const item of items) {
    if (item.type === "node") removedElementIds.add(item.id);
  }
  for (const n of pageNodes) {
    if (hasDeletedAncestor(n.parent)) removedElementIds.add(n.id);
  }
  const edgeById = new Map(pageEdges.map((e) => [e.id, e]));

  const seen = new Set<string>();
  const operations: TopologyPatchRequestPayload["patch"]["operations"] = [];

  for (const item of items) {
    const key = `${item.type}:${item.id}`;
    if (seen.has(key)) continue;
    seen.add(key);

    if (item.type === "container") {
      if (hasDeletedAncestor(containerParentById.get(item.id))) continue;
      operations.push({ op: "delete_container", id: item.id, cascade });
    } else if (item.type === "node") {
      if (hasDeletedAncestor(nodeParentById.get(item.id))) continue;
      operations.push({ op: "delete_node", id: item.id, cascade });
    } else {
      const edge = edgeById.get(item.id);
      if (edge && (removedElementIds.has(edge.from) || removedElementIds.has(edge.to))) {
        continue;
      }
      operations.push({ op: "delete_edge", id: item.id });
    }
  }

  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary:
        operations.length === 1
          ? `Delete ${items[0].type} ${items[0].id}`
          : `Delete ${operations.length} elements`,
      source: { actor: "canvas", request_id: requestId },
      operations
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
