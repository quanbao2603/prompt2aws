import React, { useMemo } from "react";
import { useViewport } from "@xyflow/react";

export interface AlignmentBox {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface AlignmentGuideLine {
  orientation: "h" | "v";
  coord: number;
  from: number;
  to: number;
}

const DEFAULT_THRESHOLD = 6;

/**
 * Computes horizontal/vertical magnetic alignment guide lines between the currently dragged
 * node and peer nodes within `threshold` flow-space pixels (deterministic, pure).
 */
export function computeAlignmentGuides(
  dragged: AlignmentBox,
  peers: ReadonlyArray<AlignmentBox>,
  threshold = DEFAULT_THRESHOLD
): AlignmentGuideLine[] {
  if (dragged.w <= 0 || dragged.h <= 0) return [];
  const dXs = [dragged.x, dragged.x + dragged.w / 2, dragged.x + dragged.w];
  const dYs = [dragged.y, dragged.y + dragged.h / 2, dragged.y + dragged.h];
  const seen = new Set<string>();
  const vertical: AlignmentGuideLine[] = [];
  const horizontal: AlignmentGuideLine[] = [];

  for (const peer of peers) {
    if (peer.id === dragged.id || peer.w <= 0 || peer.h <= 0) continue;
    const pXs = [peer.x, peer.x + peer.w / 2, peer.x + peer.w];
    const pYs = [peer.y, peer.y + peer.h / 2, peer.y + peer.h];

    for (const dx of dXs) {
      for (const px of pXs) {
        if (Math.abs(dx - px) <= threshold) {
          const coord = Math.round(((dx + px) / 2) * 10) / 10;
          const key = `v:${Math.round(coord)}`;
          if (!seen.has(key) && vertical.length < 2) {
            seen.add(key);
            vertical.push({
              orientation: "v",
              coord,
              from: Math.min(dragged.y, peer.y) - 16,
              to: Math.max(dragged.y + dragged.h, peer.y + peer.h) + 16
            });
          }
        }
      }
    }

    for (const dy of dYs) {
      for (const py of pYs) {
        if (Math.abs(dy - py) <= threshold) {
          const coord = Math.round(((dy + py) / 2) * 10) / 10;
          const key = `h:${Math.round(coord)}`;
          if (!seen.has(key) && horizontal.length < 2) {
            seen.add(key);
            horizontal.push({
              orientation: "h",
              coord,
              from: Math.min(dragged.x, peer.x) - 16,
              to: Math.max(dragged.x + dragged.w, peer.x + peer.w) + 16
            });
          }
        }
      }
    }
  }

  return [...vertical, ...horizontal];
}

interface AlignmentGuidesOverlayProps {
  dragged: AlignmentBox;
  nodes: ReadonlyArray<AlignmentBox>;
}

const AlignmentGuidesOverlay: React.FC<AlignmentGuidesOverlayProps> = ({ dragged, nodes }) => {
  const { x: vpX, y: vpY, zoom } = useViewport();
  const z = zoom || 1;
  const guides = useMemo(() => computeAlignmentGuides(dragged, nodes), [dragged, nodes]);
  if (guides.length === 0) return null;

  return (
    <svg
      data-testid="alignment-guides-overlay"
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 z-20 h-full w-full overflow-visible"
    >
      {guides.map((g) => {
        if (g.orientation === "v") {
          const sx = g.coord * z + vpX;
          const y1 = g.from * z + vpY;
          const y2 = g.to * z + vpY;
          return (
            <line
              key={`v-${g.coord}`}
              data-guide-orientation="v"
              x1={sx}
              y1={y1}
              x2={sx}
              y2={y2}
              stroke="#f59e0b"
              strokeWidth={1.25}
              strokeDasharray="4 3"
            />
          );
        }
        const sy = g.coord * z + vpY;
        const x1 = g.from * z + vpX;
        const x2 = g.to * z + vpX;
        return (
          <line
            key={`h-${g.coord}`}
            data-guide-orientation="h"
            x1={x1}
            y1={sy}
            x2={x2}
            y2={sy}
            stroke="#f59e0b"
            strokeWidth={1.25}
            strokeDasharray="4 3"
          />
        );
      })}
    </svg>
  );
};

export default AlignmentGuidesOverlay;
