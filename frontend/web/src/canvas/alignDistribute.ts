/**
 * Pure multi-select alignment & even H/V distribution (`LayoutPatch` only, zero topology mutation).
 */

import type {
  ArchitecturePage,
  LayoutOperationPayload,
  LayoutPatchRequestPayload,
  LayoutResult
} from "../api/types";
import { makeLayoutPatch } from "./pinPatchBuilder";
import { hasAncestorInSet } from "./topologyPatchBuilder";

export type AlignMode =
  | "left"
  | "center_h"
  | "right"
  | "top"
  | "middle_v"
  | "bottom"
  | "distribute_h"
  | "distribute_v";

interface RectElement {
  type: "node" | "container" | "annotation";
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface AlignComputationResult {
  operations: LayoutOperationPayload[];
  blockedReason?: string;
}

function collectAlignRectElements(
  selectedIds: readonly string[],
  layout: LayoutResult,
  page?: ArchitecturePage | null
): RectElement[] {
  const seen = new Set<string>();
  const raw: RectElement[] = [];
  for (const id of selectedIds) {
    if (seen.has(id)) continue;
    seen.add(id);
    const nodeGeom = layout.nodes?.[id];
    if (nodeGeom) {
      const r = nodeGeom.body_rect;
      raw.push({ type: "node", id, x: r.x, y: r.y, w: r.w, h: r.h });
      continue;
    }
    const contGeom = layout.containers?.[id];
    if (contGeom) {
      const r = contGeom.outer_rect;
      raw.push({ type: "container", id, x: r.x, y: r.y, w: r.w, h: r.h });
      continue;
    }
    const annGeom = layout.annotations?.[id];
    if (annGeom) {
      const r = annGeom.rect;
      raw.push({ type: "annotation", id, x: r.x, y: r.y, w: r.w, h: r.h });
    }
  }
  const parentById = new Map<string, string | null>();
  for (const c of page?.topology?.containers ?? []) parentById.set(c.id, c.parent ?? null);
  for (const n of page?.topology?.nodes ?? []) parentById.set(n.id, n.parent ?? null);
  for (const a of page?.topology?.annotations ?? []) parentById.set(a.id, a.parent ?? null);
  for (const [id, ag] of Object.entries(layout.annotations ?? {})) {
    if (!parentById.has(id)) parentById.set(id, ag.parent ?? null);
  }
  const selectedSet = new Set(raw.map((i) => i.id));
  return raw.filter((i) => !hasAncestorInSet(parentById.get(i.id), selectedSet, parentById));
}

const toPinOp = (item: RectElement, x: number, y: number): LayoutOperationPayload => ({
  op: item.type === "node" ? "pin_node" : item.type === "container" ? "pin_container" : "pin_annotation",
  id: item.id,
  position: { x: Math.round(x), y: Math.round(y) }
});

/**
 * Computes pure `PinNode`/`PinContainer`/`PinAnnotation` layout operations aligning or evenly
 * distributing `selectedIds`. Skips descendants whose ancestor container is also selected.
 */
export function computeAlignLayoutResult(
  selectedIds: readonly string[],
  layout: LayoutResult | null,
  mode: AlignMode,
  page?: ArchitecturePage | null
): AlignComputationResult {
  if (!layout || selectedIds.length < 2) return { operations: [] };
  const items = collectAlignRectElements(selectedIds, layout, page);

  if (mode === "distribute_h" || mode === "distribute_v") {
    if (items.length < 3) return { operations: [] };
    const isH = mode === "distribute_h";
    const sorted = [...items].sort((a, b) =>
      isH ? a.x - b.x || a.y - b.y || a.id.localeCompare(b.id) : a.y - b.y || a.x - b.x || a.id.localeCompare(b.id)
    );
    const first = sorted[0];
    const last = sorted[sorted.length - 1];
    const minStart = isH ? first.x : first.y;
    const maxEnd = isH ? last.x + last.w : last.y + last.h;
    const sumSpan = sorted.reduce((acc, item) => acc + (isH ? item.w : item.h), 0);
    const gap = (maxEnd - minStart - sumSpan) / (sorted.length - 1);
    if (gap < 0) {
      return { operations: [], blockedReason: "Cannot distribute evenly while selected elements overlap." };
    }
    let cursor = isH ? first.x + first.w : first.y + first.h;
    return {
      operations: sorted.map((item, idx) => {
        if (idx === 0 || idx === sorted.length - 1) return toPinOp(item, item.x, item.y);
        cursor += gap;
        const pos = Math.round(cursor);
        cursor += isH ? item.w : item.h;
        return toPinOp(item, isH ? pos : item.x, isH ? item.y : pos);
      })
    };
  }

  if (items.length < 2) return { operations: [] };
  const minX = Math.min(...items.map((i) => i.x));
  const maxRight = Math.max(...items.map((i) => i.x + i.w));
  const centerX = (minX + maxRight) / 2;
  const minY = Math.min(...items.map((i) => i.y));
  const maxBottom = Math.max(...items.map((i) => i.y + i.h));
  const middleY = (minY + maxBottom) / 2;

  return {
    operations: items.map((item) => {
      const nx = mode === "left" ? minX : mode === "center_h" ? Math.round(centerX - item.w / 2) : mode === "right" ? maxRight - item.w : item.x;
      const ny = mode === "top" ? minY : mode === "middle_v" ? Math.round(middleY - item.h / 2) : mode === "bottom" ? maxBottom - item.h : item.y;
      return toPinOp(item, nx, ny);
    })
  };
}

/**
 * Computes pure `PinNode`/`PinContainer`/`PinAnnotation` layout operations aligning or distributing `selectedIds`.
 */
export function computeAlignLayoutOps(
  selectedIds: readonly string[],
  layout: LayoutResult | null,
  mode: AlignMode,
  page?: ArchitecturePage | null
): LayoutOperationPayload[] {
  return computeAlignLayoutResult(selectedIds, layout, mode, page).operations;
}

/** Builds a pure `LayoutPatch` aligning or distributing selected elements with zero topology change. */
export function buildAlignLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  selectedIds: readonly string[],
  layout: LayoutResult | null,
  mode: AlignMode,
  requestId = `align-${mode}-${Date.now()}`,
  page?: ArchitecturePage | null
): LayoutPatchRequestPayload | null {
  const operations = computeAlignLayoutOps(selectedIds, layout, mode, page);
  if (operations.length < 2) return null;
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, operations);
}
