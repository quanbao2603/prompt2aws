/**
 * Pure multi-select alignment (`LayoutPatch` only, zero topology mutation) and
 * RAM-only clipboard copy/paste/duplicate builders (`TopologyPatch` + `PinNode`/`PinContainer`).
 */

import type {
  ArchitecturePage,
  LayoutOperationPayload,
  LayoutPatchRequestPayload,
  TopologyContainer,
  TopologyOperationPayload,
  TopologyPatchRequestPayload
} from "../api/types";
import { deepClone, type CanvasClipboardSnapshot } from "./clipboardSnapshot";
import { makeLayoutPatch } from "./pinPatchBuilder";
import { makeTopologyPatch } from "./topologyPatchBuilder";

export {
  buildAlignLayoutPatch,
  computeAlignLayoutOps,
  computeAlignLayoutResult,
  type AlignComputationResult,
  type AlignMode
} from "./alignDistribute";
export {
  captureClipboardSnapshot,
  dispatchCanvasClipboardShortcut,
  type CanvasClipboardSnapshot
} from "./clipboardSnapshot";

export interface DuplicateOpsPlan {
  topologyOperations: TopologyOperationPayload[];
  pinOperations: LayoutOperationPayload[];
  duplicatedIds: Array<{ type: "node" | "container"; id: string }>;
  idMap: Record<string, string>;
}

export interface CrossPagePastePlan extends DuplicateOpsPlan {
  topologyPatch: TopologyPatchRequestPayload;
  pinPatch: LayoutPatchRequestPayload | null;
}

export type CrossPageNextIds = Record<string, string> | readonly string[];

/** Captures selected containers, nodes, and internal connecting edges into a RAM-only snapshot. */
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

function buildPastePlanInternal(
  snapshot: CanvasClipboardSnapshot,
  targetPage: ArchitecturePage,
  options?: {
    nextIds?: CrossPageNextIds;
    explicitNullParent?: boolean;
    offsetX?: number;
    offsetY?: number;
    pasteCount?: number;
  }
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

  let nextArrIdx = 0;
  const nextIds = options?.nextIds;
  const resolveId = (origId: string): string => {
    if (Array.isArray(nextIds)) {
      while (nextArrIdx < nextIds.length) {
        const candidate = nextIds[nextArrIdx++];
        if (candidate && !usedIds.has(candidate)) {
          usedIds.add(candidate);
          return candidate;
        }
      }
    } else if (nextIds && typeof nextIds === "object") {
      const mapped = (nextIds as Record<string, string>)[origId];
      if (mapped && !usedIds.has(mapped)) {
        usedIds.add(mapped);
        return mapped;
      }
    }
    return allocateUniqueId(origId, usedIds);
  };

  const idMap: Record<string, string> = {};
  const sortedContainers = sortContainersParentsFirst(snapshot.containers);
  for (const e of sortedContainers) idMap[e.container.id] = resolveId(e.container.id);
  for (const e of snapshot.nodes) idMap[e.node.id] = resolveId(e.node.id);

  const topologyOperations: TopologyOperationPayload[] = [];
  const pinOperations: LayoutOperationPayload[] = [];
  const duplicatedIds: Array<{ type: "node" | "container"; id: string }> = [];

  const optFields = (src: Record<string, unknown>, keys: readonly string[]) => {
    const out: Record<string, unknown> = {};
    for (const k of keys) {
      const v = src[k];
      if (v != null && (typeof v !== "object" || Array.isArray(v) || Object.keys(v as object).length > 0)) out[k] = deepClone(v);
    }
    return out;
  };

  const addCopied = (
    type: "container" | "node",
    el: { id: string; kind: string; label: string; subtitle?: string | null; parent?: string | null },
    rect: { x: number; y: number; w: number; h: number } | null | undefined,
    extraKeys: readonly string[]
  ) => {
    const newId = idMap[el.id];
    const parent = el.parent ? idMap[el.parent] ?? (existingContainerIds.has(el.parent) ? el.parent : null) : null;
    const item = {
      id: newId, kind: el.kind, label: el.label,
      ...(el.subtitle != null ? { subtitle: el.subtitle } : {}),
      ...(parent != null ? { parent } : options?.explicitNullParent ? { parent: null } : {}),
      ...optFields(el as unknown as Record<string, unknown>, ["icon_ref", "metadata", ...extraKeys])
    };
    topologyOperations.push(
      (type === "container" ? { op: "add_container", container: item } : { op: "add_node", node: item }) as TopologyOperationPayload
    );
    duplicatedIds.push({ type, id: newId });
    if (rect) {
      pinOperations.push({
        op: type === "container" ? "pin_container" : "pin_node",
        id: newId,
        position: { x: Math.round(rect.x + dx), y: Math.round(rect.y + dy) },
        ...(type === "container" ? { size: { w: Math.round(rect.w), h: Math.round(rect.h) } } : {})
      } as LayoutOperationPayload);
    }
  };

  for (const { container, rect } of sortedContainers) addCopied("container", container, rect, ["border_style", "iac", "aws_ref"]);
  for (const { node, rect } of snapshot.nodes) addCopied("node", node, rect, ["catalog_ref", "iac", "pricing", "simulation", "aws_ref", "custom_data"]);

  for (const edge of snapshot.edges) {
    const newFrom = idMap[edge.from], newTo = idMap[edge.to];
    if (!newFrom || !newTo) continue;
    topologyOperations.push({
      op: "add_edge",
      edge: {
        id: resolveId(edge.id), from: newFrom, to: newTo,
        ...optFields(edge as unknown as Record<string, unknown>, ["label", "description", "direction", "relation", "iac_dependency"]),
        ...(edge.style && typeof edge.style === "object" ? { style: { ...edge.style } } : {}),
        ...(edge.simulation_action && typeof edge.simulation_action === "object" ? { simulation_action: { ...edge.simulation_action } } : {})
      }
    });
  }

  return { topologyOperations, pinOperations, duplicatedIds, idMap };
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
  return buildPastePlanInternal(snapshot, targetPage, options);
}

/** Wraps duplicate topology operations in a canonical `TopologyPatchRequestPayload`. */
export function buildDuplicateTopologyPatch(
  pageId: string,
  expectedRevision: number,
  baseTopologyFingerprint: string,
  operations: TopologyOperationPayload[],
  requestId = `dup-topo-${Date.now()}`
): TopologyPatchRequestPayload {
  return makeTopologyPatch(
    pageId,
    expectedRevision,
    baseTopologyFingerprint,
    `Duplicate ${operations.length} element(s)`,
    requestId,
    operations
  );
}

/**
 * Cross-page paste builder (`WLP-6D`): strips `parent` to `null` when the container
 * does not exist on `targetPage` and is not being created in the same paste batch.
 */
export function buildCrossPagePasteOps(
  snapshot: CanvasClipboardSnapshot,
  targetPage: ArchitecturePage,
  targetDocRevision: number,
  targetFullFp: string,
  nextIds?: CrossPageNextIds,
  options?: {
    targetTopoFp?: string;
    offsetX?: number;
    offsetY?: number;
    pasteCount?: number;
    requestId?: string;
  }
): CrossPagePastePlan {
  const plan = buildPastePlanInternal(snapshot, targetPage, {
    ...options,
    nextIds,
    explicitNullParent: true
  });
  const reqId = options?.requestId;
  const topologyPatch = buildDuplicateTopologyPatch(
    targetPage.id,
    targetDocRevision,
    options?.targetTopoFp ?? targetFullFp,
    plan.topologyOperations,
    reqId
  );
  const pinPatch =
    plan.pinOperations.length > 0
      ? buildDuplicatePinLayoutPatch(
          targetPage.id,
          targetDocRevision,
          targetFullFp,
          plan.pinOperations,
          reqId ? `${reqId}-pin` : undefined
        )
      : null;

  return { ...plan, topologyPatch, pinPatch };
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
