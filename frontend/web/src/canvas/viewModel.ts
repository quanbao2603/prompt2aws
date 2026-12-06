/**
 * Pure deterministic view-model adapter projecting Rust `LayoutResult` + `ArchitectureDocument`
 * into `@xyflow/react` nodes & edges without altering any Rust coordinates or edge waypoints.
 */

import { MarkerType, type Edge as RfEdge, type Node as RfNode } from "@xyflow/react";

import type {
  ArchitectureDocument,
  BuiltinContainerMeta,
  EdgeSemanticStylePayload,
  IntPoint,
  IntRect,
  LayoutResult,
  TopologyContainer,
  TopologyEdge,
  TopologyNode
} from "../api/types";
import { computeContainerDepth, resolveContainerGroupAsset } from "./containerPresentation";

export type PreviewDiffStatus = "added" | "updated" | "deleted" | null;

export interface PreviewDiffSets {
  addedNodes?: ReadonlySet<string>;
  updatedNodes?: ReadonlySet<string>;
  deletedNodes?: ReadonlySet<string>;
  addedContainers?: ReadonlySet<string>;
  updatedContainers?: ReadonlySet<string>;
  deletedContainers?: ReadonlySet<string>;
  addedEdges?: ReadonlySet<string>;
  updatedEdges?: ReadonlySet<string>;
  deletedEdges?: ReadonlySet<string>;
}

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
  previewStatus?: PreviewDiffStatus;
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
  previewStatus?: PreviewDiffStatus;
}

export interface OrthogonalRustEdgeData extends Record<string, unknown> {
  points: IntPoint[];
  label?: string | null;
  labelRect?: IntRect | null;
  relation?: string | null;
  style?: EdgeSemanticStylePayload | string | null;
  direction?: string;
  previewStatus?: PreviewDiffStatus;
}

export interface LayoutToFlowOptions {
  bottleneckNodeIds?: ReadonlySet<string>;
  iconAssetBySlug?: Readonly<Record<string, string>>;
  builtinContainers?: readonly BuiltinContainerMeta[];
  previewDiff?: PreviewDiffSets;
}

function resolvePreviewStatus(
  id: string,
  added?: ReadonlySet<string>,
  updated?: ReadonlySet<string>,
  deleted?: ReadonlySet<string>
): PreviewDiffStatus {
  if (added?.has(id)) return "added";
  if (deleted?.has(id)) return "deleted";
  if (updated?.has(id)) return "updated";
  return null;
}

/**
 * Deterministically maps a Rust `LayoutResult` + canonical `ArchitectureDocument` page
 * to React Flow nodes & edges, preserving exact Rust geometry and `EdgeRoute.points`.
 */
export function layoutResultToReactFlow(
  doc: ArchitectureDocument | null,
  layout: LayoutResult | null,
  options?: LayoutToFlowOptions
): { nodes: RfNode[]; edges: RfEdge[] } {
  if (!layout) {
    return { nodes: [], edges: [] };
  }

  const page = doc?.pages.find((p) => p.id === layout.page_id) ?? doc?.pages[0] ?? null;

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

  const pinnedContainers = new Set(
    Object.entries(page?.layout_overrides?.containers ?? {})
      .filter(([, ov]) => ov?.pinned === true)
      .map(([id]) => id)
  );
  const pinnedNodes = new Set(
    Object.entries(page?.layout_overrides?.nodes ?? {})
      .filter(([, ov]) => ov?.pinned === true)
      .map(([id]) => id)
  );
  const bottlenecks = options?.bottleneckNodeIds ?? new Set<string>();
  const diff = options?.previewDiff;
  const builtins = options?.builtinContainers;

  // 1. Containers sorted deterministically by (depth ASC, id ASC) so children render above parents.
  const containerEntries = Object.entries(layout.containers ?? {})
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
      iconAsset: meta?.icon_ref?.asset ?? resolveContainerGroupAsset(kind, builtins, true),
      headerHeight: geom.header_rect.h,
      width: geom.outer_rect.w,
      height: geom.outer_rect.h,
      depth,
      previewStatus: resolvePreviewStatus(
        id,
        diff?.addedContainers,
        diff?.updatedContainers,
        diff?.deletedContainers
      )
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
  const bySlug = options?.iconAssetBySlug;
  const nodeEntries = Object.entries(layout.nodes ?? {}).sort(([a], [b]) => a.localeCompare(b));
  for (const [id, geom] of nodeEntries) {
    const meta = nodeMap.get(id);
    const slug = meta?.catalog_ref?.slug ?? meta?.icon_ref?.slug ?? meta?.kind ?? "service";
    const entryId = meta?.catalog_ref?.entry_id?.toLowerCase();
    const entryTail =
      entryId && entryId.includes(":") ? entryId.slice(entryId.lastIndexOf(":") + 1) : undefined;
    const labelKey = meta?.label?.trim().toLowerCase();
    const iconAsset =
      (entryId ? bySlug?.[entryId] : undefined) ??
      bySlug?.[slug.toLowerCase()] ??
      (entryTail ? bySlug?.[entryTail] : undefined) ??
      (labelKey ? bySlug?.[labelKey] : undefined) ??
      meta?.catalog_ref?.asset ??
      meta?.icon_ref?.asset ??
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
      height: geom.body_rect.h,
      previewStatus: resolvePreviewStatus(
        id,
        diff?.addedNodes,
        diff?.updatedNodes,
        diff?.deletedNodes
      )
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

  // 3. Edges preserving exact Rust orthogonal waypoints (`EdgeRoute.points`) and `label_rect`.
  const edgeEntries = Object.entries(layout.edges ?? {}).sort(([a], [b]) => a.localeCompare(b));
  const rfEdges: RfEdge[] = [];
  for (const [id, route] of edgeEntries) {
    const meta = edgeMap.get(id);
    if (!meta) continue;
    const previewStatus = resolvePreviewStatus(
      id,
      diff?.addedEdges,
      diff?.updatedEdges,
      diff?.deletedEdges
    );
    const direction = (meta.direction ?? "one_way").toLowerCase();
    const showEndArrow = direction !== "none";
    const isBidirectional = direction === "bidirectional";
    const data: OrthogonalRustEdgeData = {
      points: route.points,
      label: meta.label ?? null,
      labelRect: route.label_rect ?? null,
      relation: meta.relation ?? null,
      style: meta.style ?? null,
      direction,
      previewStatus
    };
    const isAnimated =
      previewStatus === "added" ||
      (typeof meta.style === "object" && meta.style !== null && meta.style.animated === true);
    rfEdges.push({
      id,
      source: meta.from,
      target: meta.to,
      type: "orthogonalRust",
      animated: isAnimated,
      zIndex: 50,
      ...(showEndArrow ? { markerEnd: { type: MarkerType.ArrowClosed } } : {}),
      ...(isBidirectional ? { markerStart: { type: MarkerType.ArrowClosed } } : {}),
      data
    });
  }

  return { nodes: rfNodes, edges: rfEdges };
}
