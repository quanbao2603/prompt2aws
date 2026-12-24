/**
 * Pure deterministic view-model adapter projecting Rust `LayoutResult` + `ArchitectureDocument`
 * into `@xyflow/react` nodes & edges without altering any Rust coordinates or edge waypoints.
 */

import { MarkerType, type Edge as RfEdge, type Node as RfNode } from "@xyflow/react";

import type {
  AnnotationKind,
  ArchitectureDocument,
  BuiltinContainerMeta,
  EdgeRoutingStyleValue,
  EdgeSemanticStylePayload,
  IntPoint,
  IntRect,
  LayoutResult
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
  description?: string | null;
  parent?: string | null;
  pinned: boolean;
  iconAsset?: string | null;
  headerHeight: number;
  headerRect?: IntRect;
  titleRect?: IntRect;
  iconRect?: IntRect | null;
  collapsed?: boolean;
  width: number;
  height: number;
  depth: number;
  previewStatus?: PreviewDiffStatus;
}

export interface AwsServiceNodeData extends Record<string, unknown> {
  kind: string;
  label: string;
  subtitle?: string | null;
  description?: string | null;
  slug: string;
  parent?: string | null;
  pinned: boolean;
  bottleneck: boolean;
  iconAsset?: string | null;
  bodyRect?: IntRect;
  labelRect?: IntRect | null;
  labelLines: string[];
  subtitleLines?: string[];
  labelPosition?: "bottom" | "top" | "right" | "left";
  width: number;
  height: number;
  previewStatus?: PreviewDiffStatus;
}

export interface OrthogonalRustEdgeData extends Record<string, unknown> {
  points: IntPoint[];
  routingStyle?: EdgeRoutingStyleValue | null;
  label?: string | null;
  labelLines: string[];
  labelTruncated?: boolean;
  labelRect?: IntRect | null;
  description?: string | null;
  relation?: string | null;
  style?: EdgeSemanticStylePayload | string | null;
  direction?: string;
  previewStatus?: PreviewDiffStatus;
}

export interface AwsAnnotationNodeData extends Record<string, unknown> {
  kind: AnnotationKind;
  text: string;
  lines: string[];
  attach_to?: string | null;
  attachLabel?: string | null;
  parent?: string | null;
  pinned: boolean;
  width: number;
  height: number;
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
  const toMap = <T extends { id: string }>(arr?: T[]) => new Map((arr ?? []).map((x) => [x.id, x]));
  const toPinned = (ov?: Record<string, { pinned?: boolean }>) =>
    new Set(Object.entries(ov ?? {}).filter(([, v]) => v?.pinned === true).map(([k]) => k));
  const containerMap = toMap(page?.topology.containers);
  const nodeMap = toMap(page?.topology.nodes);
  const edgeMap = toMap(page?.topology.edges);
  const annotationMap = toMap(page?.topology.annotations);
  const pinnedContainers = toPinned(page?.layout_overrides?.containers);
  const pinnedNodes = toPinned(page?.layout_overrides?.nodes);
  const pinnedAnnotations = toPinned(page?.layout_overrides?.annotations);
  const bottlenecks = options?.bottleneckNodeIds ?? new Set<string>();
  const diff = options?.previewDiff;
  const builtins = options?.builtinContainers;

  const metaDesc = (m?: { metadata?: Record<string, unknown> }) =>
    typeof m?.metadata?.description === "string" ? m.metadata.description : null;

  const rfNodes: RfNode[] = Object.entries(layout.containers ?? {})
    .map(([id, geom]) => ({ id, geom, depth: computeContainerDepth(id, containerMap) }))
    .sort((a, b) => a.depth - b.depth || a.id.localeCompare(b.id))
    .map(({ id, geom, depth }) => {
    const r = geom.outer_rect, m = containerMap.get(id), kind = m?.kind ?? "generic_group";
    return {
      id, type: "awsContainer", dragHandle: ".p2a-container-drag-handle",
      position: { x: r.x, y: r.y }, width: r.w, height: r.h, zIndex: 1 + depth, draggable: true, selectable: true,
      style: { width: r.w, height: r.h },
      data: {
        kind, label: m?.label ?? id, subtitle: m?.subtitle ?? null, description: metaDesc(m), parent: m?.parent ?? null,
        pinned: pinnedContainers.has(id), iconAsset: m?.icon_ref?.asset ?? resolveContainerGroupAsset(kind, builtins, true),
        headerHeight: geom.header_rect.h, headerRect: geom.header_rect,
        ...(geom.title_rect ? { titleRect: geom.title_rect } : {}),
        ...(geom.icon_rect !== undefined ? { iconRect: geom.icon_rect } : {}),
        ...(geom.collapsed !== undefined ? { collapsed: geom.collapsed } : {}),
        width: r.w, height: r.h, depth,
        previewStatus: resolvePreviewStatus(id, diff?.addedContainers, diff?.updatedContainers, diff?.deletedContainers)
      }
    };
  });

  const bySlug = options?.iconAssetBySlug;
  for (const [id, geom] of Object.entries(layout.nodes ?? {}).sort(([a], [b]) => a.localeCompare(b))) {
    const r = geom.body_rect, m = nodeMap.get(id);
    const slug = m?.catalog_ref?.slug ?? m?.icon_ref?.slug ?? m?.kind ?? "service";
    const entryId = m?.catalog_ref?.entry_id?.toLowerCase();
    const entryTail = entryId?.includes(":") ? entryId.slice(entryId.lastIndexOf(":") + 1) : undefined;
    const labelKey = m?.label?.trim().toLowerCase();
    const iconAsset =
      (entryId && bySlug?.[entryId]) || bySlug?.[slug.toLowerCase()] || (entryTail && bySlug?.[entryTail]) ||
      (labelKey && bySlug?.[labelKey]) || m?.catalog_ref?.asset || m?.icon_ref?.asset || null;
    rfNodes.push({
      id, type: "awsService", position: { x: r.x, y: r.y },
      width: r.w, height: r.h, zIndex: 100, draggable: true, selectable: true, style: { width: r.w, height: r.h },
      data: {
        kind: m?.kind ?? "aws_service", label: m?.label ?? (geom.label_lines.join(" ") || id),
        subtitle: m?.subtitle ?? null, description: metaDesc(m),
        slug, parent: m?.parent ?? null, pinned: pinnedNodes.has(id),
        bottleneck: bottlenecks.has(id), iconAsset, bodyRect: r, labelRect: geom.label_rect,
        labelLines: geom.label_lines,
        ...(geom.subtitle_lines ? { subtitleLines: geom.subtitle_lines } : {}),
        ...(geom.label_position ? { labelPosition: geom.label_position } : {}),
        width: r.w, height: r.h, previewStatus: resolvePreviewStatus(id, diff?.addedNodes, diff?.updatedNodes, diff?.deletedNodes)
      }
    });
  }

  const rfEdges: RfEdge[] = [];
  for (const [id, route] of Object.entries(layout.edges ?? {}).sort(([a], [b]) => a.localeCompare(b))) {
    const m = edgeMap.get(id);
    if (!m) continue;
    const previewStatus = resolvePreviewStatus(id, diff?.addedEdges, diff?.updatedEdges, diff?.deletedEdges);
    const direction = (m.direction ?? "one_way").toLowerCase();
    const labelLines =
      Array.isArray(route.label_lines) && route.label_lines.length > 0
        ? route.label_lines
        : m.label?.trim()
          ? [m.label.trim()]
          : [];
    const data: OrthogonalRustEdgeData = {
      points: route.points,
      routingStyle: route.routing_style ?? page?.layout_overrides?.edges?.[id]?.routing_style ?? null,
      label: m.label ?? null, labelLines,
      labelTruncated: Boolean(route.label_truncated), labelRect: route.label_rect ?? null,
      description: m.description ?? null, relation: m.relation ?? null,
      style: m.style ?? null, direction, previewStatus
    };
    rfEdges.push({
      id, source: m.from, target: m.to, type: "orthogonalRust", zIndex: 50,
      animated: previewStatus === "added" || (typeof m.style === "object" && m.style !== null && m.style.animated === true),
      ...(direction !== "none" ? { markerEnd: { type: MarkerType.ArrowClosed } } : {}),
      ...(direction === "bidirectional" ? { markerStart: { type: MarkerType.ArrowClosed } } : {}),
      data
    });
  }

  for (const [id, geom] of Object.entries(layout.annotations ?? {}).sort(([a], [b]) => a.localeCompare(b))) {
    const m = annotationMap.get(id);
    const r = geom.rect;
    const kind: AnnotationKind = m?.kind ?? geom.kind ?? "note";
    const lines = Array.isArray(geom.lines) && geom.lines.length > 0 ? geom.lines : m?.text ? m.text.split("\n") : [id];
    const attachId = m?.attach_to ?? geom.attach_to ?? null;
    const attachLabel = attachId
      ? containerMap.get(attachId)?.label ?? nodeMap.get(attachId)?.label ?? edgeMap.get(attachId)?.label ?? attachId
      : null;
    const data: AwsAnnotationNodeData = {
      kind,
      text: m?.text ?? lines.join("\n"),
      lines,
      attach_to: attachId,
      attachLabel,
      parent: m?.parent ?? geom.parent ?? null,
      pinned: Boolean(geom.pinned) || pinnedAnnotations.has(id),
      width: r.w,
      height: r.h
    };
    rfNodes.push({
      id,
      type: "awsAnnotation",
      position: { x: r.x, y: r.y },
      width: r.w,
      height: r.h,
      zIndex: 150,
      draggable: true,
      selectable: true,
      style: { width: r.w, height: r.h },
      data
    });
  }
  return { nodes: rfNodes, edges: rfEdges };
}
