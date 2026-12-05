/**
 * Pure multi-select alignment (`LayoutPatch` only, zero topology mutation) and
 * RAM-only clipboard copy/paste/duplicate builders (`TopologyPatch` + `PinNode`/`PinContainer`).
 */

import type {
  ArchitecturePage,
  IntRect,
  LayoutOperationPayload,
  LayoutPatchRequestPayload,
  LayoutResult,
  TopologyContainer,
  TopologyEdge,
  TopologyNode,
  TopologyOperationPayload,
  TopologyPatchRequestPayload
} from "../api/types";
import { makeLayoutPatch } from "./pinPatchBuilder";

export type AlignMode = "left" | "center_h" | "right" | "top" | "middle_v" | "bottom";

interface RectElement {
  type: "node" | "container";
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface CanvasClipboardSnapshot {
  containers: Array<{ container: TopologyContainer; rect: IntRect | null }>;
  nodes: Array<{ node: TopologyNode; rect: IntRect | null }>;
  edges: TopologyEdge[];
}

export interface DuplicateOpsPlan {
  topologyOperations: TopologyOperationPayload[];
  pinOperations: LayoutOperationPayload[];
  duplicatedIds: Array<{ type: "node" | "container"; id: string }>;
  idMap: Record<string, string>;
}

/**
 * Computes pure `PinNode`/`PinContainer` layout operations aligning `selectedIds`
 * along the combined bounding box edge or centerline. Never mutates topology.
 */
export function computeAlignLayoutOps(
  selectedIds: readonly string[],
  layout: LayoutResult | null,
  mode: AlignMode
): LayoutOperationPayload[] {
  if (!layout || selectedIds.length < 2) return [];

  const seen = new Set<string>();
  const items: RectElement[] = [];
  for (const id of selectedIds) {
    if (seen.has(id)) continue;
    seen.add(id);
    const nodeGeom = layout.nodes?.[id];
    if (nodeGeom) {
      const r = nodeGeom.body_rect;
      items.push({ type: "node", id, x: r.x, y: r.y, w: r.w, h: r.h });
      continue;
    }
    const contGeom = layout.containers?.[id];
    if (contGeom) {
      const r = contGeom.outer_rect;
      items.push({ type: "container", id, x: r.x, y: r.y, w: r.w, h: r.h });
    }
  }
  if (items.length < 2) return [];

  const minX = Math.min(...items.map((i) => i.x));
  const maxRight = Math.max(...items.map((i) => i.x + i.w));
  const centerX = (minX + maxRight) / 2;
  const minY = Math.min(...items.map((i) => i.y));
  const maxBottom = Math.max(...items.map((i) => i.y + i.h));
  const middleY = (minY + maxBottom) / 2;

  return items.map((item) => {
    let nx = item.x;
    let ny = item.y;
    switch (mode) {
      case "left":
        nx = minX;
        break;
      case "center_h":
        nx = Math.round(centerX - item.w / 2);
        break;
      case "right":
        nx = maxRight - item.w;
        break;
      case "top":
        ny = minY;
        break;
      case "middle_v":
        ny = Math.round(middleY - item.h / 2);
        break;
      case "bottom":
        ny = maxBottom - item.h;
        break;
    }
    return {
      op: item.type === "node" ? "pin_node" : "pin_container",
      id: item.id,
      position: { x: Math.round(nx), y: Math.round(ny) }
    };
  });
}

/** Builds a pure `LayoutPatch` aligning selected elements with zero topology change. */
export function buildAlignLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  selectedIds: readonly string[],
  layout: LayoutResult | null,
  mode: AlignMode,
  requestId = `align-${mode}-${Date.now()}`
): LayoutPatchRequestPayload | null {
  const operations = computeAlignLayoutOps(selectedIds, layout, mode);
  if (operations.length < 2) return null;
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, operations);
}

/** Captures selected containers, nodes, and internal connecting edges into a RAM-only snapshot. */
export function captureClipboardSnapshot(
  selectedIds: ReadonlySet<string>,
  page: ArchitecturePage | null,
  layout: LayoutResult | null
): CanvasClipboardSnapshot | null {
  if (!page || selectedIds.size === 0) return null;

  const containers = (page.topology?.containers ?? [])
    .filter((c) => selectedIds.has(c.id))
    .map((container) => ({
      container: { ...container },
      rect: layout?.containers?.[container.id]?.outer_rect ?? null
    }));

  const nodes = (page.topology?.nodes ?? [])
    .filter((n) => selectedIds.has(n.id))
    .map((node) => ({
      node: { ...node },
      rect: layout?.nodes?.[node.id]?.body_rect ?? null
    }));

  if (containers.length === 0 && nodes.length === 0) return null;

  const copiedIds = new Set<string>([
    ...containers.map((c) => c.container.id),
    ...nodes.map((n) => n.node.id)
  ]);
  const edges = (page.topology?.edges ?? [])
    .filter((e) => copiedIds.has(e.from) && copiedIds.has(e.to))
    .map((e) => ({ ...e }));

  return { containers, nodes, edges };
}

function allocateUniqueId(baseId: string, usedIds: Set<string>): string {
  const stem = baseId.replace(/_copy(?:_\d+)?$/, "") || "item";
  let candidate = `${stem}_copy`;
  let idx = 2;
  while (usedIds.has(candidate)) {
    candidate = `${stem}_copy_${idx}`;
    idx += 1;
  }
  usedIds.add(candidate);
  return candidate;
}

function sortContainersParentsFirst<T extends { container: TopologyContainer }>(items: T[]): T[] {
  const byId = new Set(items.map((i) => i.container.id));
  const depthOf = (c: TopologyContainer): number => {
    let depth = 0;
    let cur = c.parent;
    const seen = new Set<string>([c.id]);
    while (cur && byId.has(cur) && !seen.has(cur)) {
      seen.add(cur);
      depth += 1;
      const parentObj = items.find((x) => x.container.id === cur);
      cur = parentObj?.container.parent;
    }
    return depth;
  };
  return [...items].sort((a, b) => depthOf(a.container) - depthOf(b.container));
}

/**
 * Generates collision-free stable IDs, remaps `parent` and internal edges, offsets
 * coordinates by `(+40, +40)` (scaled by `pasteCount`), and emits separated
 * `TopologyOperationPayload[]` + `LayoutOperationPayload[]` for 2-step CAS commit.
 */
export function buildDuplicateTopologyAndPinOps(
  snapshot: CanvasClipboardSnapshot,
  targetPage: ArchitecturePage,
  options?: { offsetX?: number; offsetY?: number; pasteCount?: number }
): DuplicateOpsPlan {
  const step = Math.max(1, options?.pasteCount ?? 1);
  const dx = Math.round((options?.offsetX ?? 40) * step);
  const dy = Math.round((options?.offsetY ?? 40) * step);

  const existingContainerIds = new Set((targetPage.topology?.containers ?? []).map((c) => c.id));
  const usedIds = new Set<string>([
    ...existingContainerIds,
    ...(targetPage.topology?.nodes ?? []).map((n) => n.id),
    ...(targetPage.topology?.edges ?? []).map((e) => e.id)
  ]);

  const idMap: Record<string, string> = {};
  const sortedContainers = sortContainersParentsFirst(snapshot.containers);
  for (const entry of sortedContainers) {
    idMap[entry.container.id] = allocateUniqueId(entry.container.id, usedIds);
  }
  for (const entry of snapshot.nodes) {
    idMap[entry.node.id] = allocateUniqueId(entry.node.id, usedIds);
  }

  const topologyOperations: TopologyOperationPayload[] = [];
  const pinOperations: LayoutOperationPayload[] = [];
  const duplicatedIds: Array<{ type: "node" | "container"; id: string }> = [];

  for (const { container, rect } of sortedContainers) {
    const newId = idMap[container.id];
    const remappedParent = container.parent
      ? idMap[container.parent] ?? (existingContainerIds.has(container.parent) ? container.parent : null)
      : null;

    topologyOperations.push({
      op: "add_container",
      container: {
        id: newId,
        kind: container.kind,
        label: container.label,
        ...(container.subtitle != null ? { subtitle: container.subtitle } : {}),
        ...(remappedParent != null ? { parent: remappedParent } : {}),
        ...(container.icon_ref != null ? { icon_ref: container.icon_ref } : {}),
        ...(container.border_style != null ? { border_style: container.border_style } : {}),
        ...(container.metadata && Object.keys(container.metadata).length > 0
          ? { metadata: { ...container.metadata } }
          : {})
      }
    });
    duplicatedIds.push({ type: "container", id: newId });

    if (rect) {
      pinOperations.push({
        op: "pin_container",
        id: newId,
        position: { x: Math.round(rect.x + dx), y: Math.round(rect.y + dy) },
        size: { w: Math.round(rect.w), h: Math.round(rect.h) }
      });
    }
  }

  for (const { node, rect } of snapshot.nodes) {
    const newId = idMap[node.id];
    const remappedParent = node.parent
      ? idMap[node.parent] ?? (existingContainerIds.has(node.parent) ? node.parent : null)
      : null;

    topologyOperations.push({
      op: "add_node",
      node: {
        id: newId,
        kind: node.kind,
        label: node.label,
        ...(node.subtitle != null ? { subtitle: node.subtitle } : {}),
        ...(remappedParent != null ? { parent: remappedParent } : {}),
        ...(node.catalog_ref != null ? { catalog_ref: { ...node.catalog_ref } } : {}),
        ...(node.icon_ref != null ? { icon_ref: { ...node.icon_ref } } : {}),
        ...(node.metadata && Object.keys(node.metadata).length > 0
          ? { metadata: { ...node.metadata } }
          : {})
      }
    });
    duplicatedIds.push({ type: "node", id: newId });

    if (rect) {
      pinOperations.push({
        op: "pin_node",
        id: newId,
        position: { x: Math.round(rect.x + dx), y: Math.round(rect.y + dy) }
      });
    }
  }

  for (const edge of snapshot.edges) {
    const newFrom = idMap[edge.from];
    const newTo = idMap[edge.to];
    if (!newFrom || !newTo) continue;
    const newEdgeId = allocateUniqueId(edge.id, usedIds);
    topologyOperations.push({
      op: "add_edge",
      edge: {
        id: newEdgeId,
        from: newFrom,
        to: newTo,
        ...(edge.label != null ? { label: edge.label } : {}),
        ...(edge.direction ? { direction: edge.direction } : {}),
        ...(edge.relation != null ? { relation: edge.relation } : {}),
        ...(edge.style && typeof edge.style === "object" ? { style: edge.style } : {})
      }
    });
  }

  return { topologyOperations, pinOperations, duplicatedIds, idMap };
}

/** Wraps duplicate topology operations in a canonical `TopologyPatchRequestPayload`. */
export function buildDuplicateTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  operations: TopologyOperationPayload[],
  requestId = `dup-topo-${Date.now()}`
): TopologyPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: pageId,
      base_topology_fingerprint: baseTopologyFingerprint,
      summary: `Duplicate ${operations.length} element(s)`,
      source: { actor: "canvas", request_id: requestId },
      operations
    }
  };
}

/** Wraps duplicate pin operations in a canonical `LayoutPatchRequestPayload`. */
export function buildDuplicatePinLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  operations: LayoutOperationPayload[],
  requestId = `dup-pin-${Date.now()}`
): LayoutPatchRequestPayload {
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, operations);
}

/** Dispatches Ctrl/Cmd + C / V / D shortcuts when canvas has focus outside form inputs. */
export function dispatchCanvasClipboardShortcut(
  e: KeyboardEvent,
  selectedIds: readonly string[],
  handlers: {
    onCopy?: (ids: string[]) => void;
    onPaste?: () => void;
    onDuplicate?: (ids: string[]) => void;
  }
): void {
  const target = e.target as HTMLElement | null;
  if (
    target &&
    (target.tagName === "INPUT" ||
      target.tagName === "TEXTAREA" ||
      target.tagName === "SELECT" ||
      target.isContentEditable)
  ) {
    return;
  }
  if (!(e.ctrlKey || e.metaKey)) return;
  const key = e.key.toLowerCase();
  if (key === "c" && selectedIds.length > 0 && handlers.onCopy) {
    e.preventDefault();
    handlers.onCopy([...selectedIds]);
  } else if (key === "v" && handlers.onPaste) {
    e.preventDefault();
    handlers.onPaste();
  } else if (key === "d" && selectedIds.length > 0 && handlers.onDuplicate) {
    e.preventDefault();
    handlers.onDuplicate([...selectedIds]);
  }
}
