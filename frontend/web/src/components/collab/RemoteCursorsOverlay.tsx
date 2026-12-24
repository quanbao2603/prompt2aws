import React from "react";
import { useViewport } from "@xyflow/react";

import type { CollabRemoteCursor } from "../../collab/p2pCollab";

export interface RemoteCursorsOverlayProps {
  cursors: readonly CollabRemoteCursor[];
  activePageId: string;
}

export const RemoteCursorsOverlay: React.FC<RemoteCursorsOverlayProps> = ({ cursors, activePageId }) => {
  const { x: vx, y: vy, zoom } = useViewport();
  const visible = cursors.filter((c) => !activePageId || c.pageId === activePageId);
  if (visible.length === 0) return null;

  return (
    <div className="pointer-events-none absolute inset-0 z-30 overflow-hidden" data-testid="remote-cursors-layer">
      {visible.map((c) => {
        const tx = Math.round(c.x * zoom + vx);
        const ty = Math.round(c.y * zoom + vy);
        return (
          <div
            key={c.peerId}
            data-testid={`remote-cursor-${c.peerId}`}
            className="p2a-collab-cursor"
            style={{ transform: `translate3d(${tx}px, ${ty}px, 0)` }}
          >
            <svg width="16" height="18" viewBox="0 0 16 18" aria-hidden="true" className="drop-shadow">
              <path d="M1 1l12.5 6.2-5.4 1.5-1.8 5.4L1 1Z" fill={c.color} stroke="#0f172a" strokeWidth="1.1" />
            </svg>
            <span
              style={{ backgroundColor: c.color }}
              className="ml-2 inline-block rounded-full px-2 py-0.5 text-[10.5px] leading-tight font-bold text-slate-950 shadow"
            >
              {c.name}
            </span>
          </div>
        );
      })}
    </div>
  );
};

export default RemoteCursorsOverlay;
