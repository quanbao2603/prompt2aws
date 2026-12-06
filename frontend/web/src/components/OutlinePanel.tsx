import React from "react";
import { ArrowUpRight, Box, Layers } from "lucide-react";

import type { ArchitecturePage } from "../api/types";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";

interface OutlinePanelProps {
  page: ArchitecturePage | null;
  selected: SelectedElement | null;
  onSelect: (sel: SelectedElement) => void;
}

const rowCls = (active: boolean) =>
  `flex w-full items-center justify-between rounded px-2 py-1 text-left ${
    active ? "bg-[var(--p2a-accent-bg)] font-semibold text-[var(--p2a-text)]" : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
  }`;

const hdrCls = "mb-1 flex items-center gap-1 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]";

export const OutlinePanel: React.FC<OutlinePanelProps> = ({ page, selected, onSelect }) => {
  if (!page) {
    return (
      <div className="flex-1 overflow-y-auto p-2 text-xs">
        <p className="p-3 text-center text-[var(--p2a-text-muted)]">No active architecture document.</p>
      </div>
    );
  }
  const containers = page.topology?.containers ?? [];
  const nodes = page.topology?.nodes ?? [];
  const edges = page.topology?.edges ?? [];

  return (
    <div className="flex-1 overflow-y-auto p-2 text-xs">
      <div className="space-y-3">
        <div>
          <div className={hdrCls}><Layers className="h-3 w-3" /> Containers ({containers.length})</div>
          <div className="space-y-0.5">
            {containers.map((c) => (
              <button key={c.id} type="button" onClick={() => onSelect({ type: "container", id: c.id })} className={rowCls(selected?.id === c.id)}>
                <span className="truncate">{c.label}</span>
                <span className="ml-1 shrink-0 text-[10px] text-[var(--p2a-text-muted)]">{c.kind}</span>
              </button>
            ))}
          </div>
        </div>
        <div>
          <div className={hdrCls}><Box className="h-3 w-3" /> Services ({nodes.length})</div>
          <div className="space-y-0.5">
            {nodes.map((n) => (
              <button key={n.id} type="button" onClick={() => onSelect({ type: "node", id: n.id })} className={rowCls(selected?.id === n.id)}>
                <span className="truncate">{n.label}</span>
                <span className="ml-1 shrink-0 font-mono text-[10px] text-[var(--p2a-text-muted)]">{n.catalog_ref?.slug ?? n.kind}</span>
              </button>
            ))}
          </div>
        </div>
        <div>
          <div className={hdrCls}><ArrowUpRight className="h-3 w-3" /> Edges ({edges.length})</div>
          <div className="space-y-0.5">
            {edges.map((e) => (
              <button key={e.id} type="button" data-testid={`outline-edge-${e.id}`} onClick={() => onSelect({ type: "edge", id: e.id })} className={rowCls(selected?.type === "edge" && selected?.id === e.id)}>
                <span className="truncate">{e.label || `${e.from} → ${e.to}`}</span>
                <span className="ml-1 shrink-0 font-mono text-[10px] text-[var(--p2a-text-muted)]">{e.relation ?? e.direction ?? "one_way"}</span>
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
};
