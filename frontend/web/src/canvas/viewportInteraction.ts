/**
 * Pure CanvasViewport interaction helpers (keyboard guards, Arrow nudge deltas,
 * multi-select reparenting diff, and drop-target label resolution).
 */

import type { Node as RfNode } from "@xyflow/react";

import { findDropTargetContainer } from "./containerPresentation";

export const CATALOG_DRAG_MIME = "application/p2a-catalog-entry";

const NUDGE_DIRS: Record<string, readonly [number, number]> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1]
};

export function isEditableKeyTarget(target: EventTarget | null): boolean {
  const el = target as HTMLElement | null;
  return Boolean(el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)));
}

export function computeNudgeDelta(key: string, shiftKey: boolean): { dx: number; dy: number } | null {
  const d = NUDGE_DIRS[key];
  if (!d) return null;
  const step = shiftKey ? 20 : 2;
  return { dx: d[0] * step, dy: d[1] * step };
}

const nodeRect = (n: RfNode, dw: number, dh: number) => ({
  x: n.position.x, y: n.position.y,
  w: Number(n.width ?? n.style?.width ?? dw),
  h: Number(n.height ?? n.style?.height ?? dh)
});

export function buildContainerBoxes(all: RfNode[]) {
  return all
    .filter((n) => n.type === "awsContainer")
    .map((n) => ({ id: n.id, outer_rect: nodeRect(n, 240, 160), depth: n.zIndex ?? 1 }));
}

export interface NodeReparentMove {
  id: string;
  parent: string | null;
  position: { x: number; y: number };
}

export function computeMultiReparentMoves(
  dragged: RfNode[],
  boxes: ReturnType<typeof buildContainerBoxes>
): NodeReparentMove[] {
  const moves: NodeReparentMove[] = [];
  for (const n of dragged) {
    if (n.type !== "awsService") continue;
    const nextParent = findDropTargetContainer(nodeRect(n, 64, 64), boxes);
    const curParent = (n.data as { parent?: string | null } | undefined)?.parent ?? null;
    if (nextParent !== curParent) moves.push({ id: n.id, parent: nextParent, position: { x: n.position.x, y: n.position.y } });
  }
  return moves;
}

export function resolveContainerDisplayName(nodes: RfNode[], containerId: string | null): string | null {
  if (!containerId) return null;
  const match = nodes.find((n) => n.id === containerId);
  const label = (match?.data as { label?: string } | undefined)?.label?.trim();
  return label || containerId;
}
