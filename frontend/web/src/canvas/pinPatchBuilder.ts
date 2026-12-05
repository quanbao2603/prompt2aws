/**
 * Pure `LayoutPatch` builders pinning ONLY explicitly dragged/resized elements (`P0-8`).
 * Never mutates topology and NEVER emits implicit full-diagram anchors.
 */

import type { LayoutPatchRequestPayload } from "../api/types";

export type QuickConnectDirection = "top" | "right" | "bottom" | "left";

export interface PinElementTarget {
  type: "node" | "container";
  id: string;
  x: number;
  y: number;
  w?: number;
  h?: number;
}

export function makeLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  requestId: string,
  operations: LayoutPatchRequestPayload["patch"]["operations"]
): LayoutPatchRequestPayload {
  return {
    expected_document_revision: expectedRevision,
    patch: {
      patch_kind: "layout",
      patch_version: 1,
      target_page_id: pageId,
      base_full_fingerprint: baseFullFingerprint,
      source: { actor: "canvas", request_id: requestId },
      operations
    }
  };
}

/** Builds a pure `LayoutPatch` pinning ONLY the explicitly touched nodes/containers. */
export function buildBatchPinLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  items: PinElementTarget[],
  requestId: string
): LayoutPatchRequestPayload {
  return makeLayoutPatch(
    pageId,
    expectedRevision,
    baseFullFingerprint,
    requestId,
    items.map((item) => ({
      op: item.type === "node" ? "pin_node" : "pin_container",
      id: item.id,
      position: { x: Math.round(item.x), y: Math.round(item.y) },
      ...(item.w !== undefined && item.h !== undefined
        ? { size: { w: Math.round(item.w), h: Math.round(item.h) } }
        : {})
    }))
  );
}

/** Builds a pure `LayoutPatch` pinning a single dragged node. */
export function buildPinNodeLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  nodeId: string,
  x: number,
  y: number,
  requestId: string
): LayoutPatchRequestPayload {
  return buildBatchPinLayoutPatch(
    pageId,
    expectedRevision,
    baseFullFingerprint,
    [{ type: "node", id: nodeId, x, y }],
    requestId
  );
}

/** Builds a pure `LayoutPatch` pinning a single dragged container. */
export function buildPinContainerLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  containerId: string,
  x: number,
  y: number,
  requestId: string
): LayoutPatchRequestPayload {
  return buildBatchPinLayoutPatch(
    pageId,
    expectedRevision,
    baseFullFingerprint,
    [{ type: "container", id: containerId, x, y }],
    requestId
  );
}

/** Builds a pure `LayoutPatch` removing a manual pin so Rust auto-layout manages it again. */
export function buildUnpinLayoutPatch(
  pageId: string,
  expectedRevision: number,
  baseFullFingerprint: string,
  elementType: "node" | "container",
  id: string,
  requestId: string
): LayoutPatchRequestPayload {
  return makeLayoutPatch(pageId, expectedRevision, baseFullFingerprint, requestId, [
    { op: elementType === "node" ? "unpin_node" : "unpin_container", id }
  ]);
}

/** Computes target canvas position when branching a single service from `sourceRect` via quick-connect. */
export function computeDirectionalPosition(
  sourceRect: { x: number; y: number; w: number; h: number },
  direction: QuickConnectDirection
): { x: number; y: number } {
  const dx = Math.max(185, Math.round(sourceRect.w + 115));
  const dy = Math.max(145, Math.round(sourceRect.h + 85));
  switch (direction) {
    case "right":
      return { x: Math.round(sourceRect.x + dx), y: Math.round(sourceRect.y) };
    case "left":
      return { x: Math.round(sourceRect.x - dx), y: Math.round(sourceRect.y) };
    case "bottom":
      return { x: Math.round(sourceRect.x), y: Math.round(sourceRect.y + dy) };
    case "top":
      return { x: Math.round(sourceRect.x), y: Math.round(sourceRect.y - dy) };
  }
}
