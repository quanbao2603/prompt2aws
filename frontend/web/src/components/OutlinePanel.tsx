import React from "react";
import { Box, Layers } from "lucide-react";

import type { ArchitecturePage } from "../api/types";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";

interface OutlinePanelProps {
  page: ArchitecturePage | null;
  selected: SelectedElement | null;
  onSelect: (sel: SelectedElement) => void;
}

export const OutlinePanel: React.FC<OutlinePanelProps> = ({ page, selected, onSelect }) => {
  if (!page) {
    return (
      <div className="flex-1 overflow-y-auto p-2 text-xs">
        <p className="p-3 text-center text-[var(--p2a-text-muted)]">
          No active architecture document.
        </p>
      </div>
    );
  }

  return (
    <div className="flex-1 overflow-y-auto p-2 text-xs">
      <div className="space-y-3">
        <div>
          <div className="mb-1 flex items-center gap-1 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
            <Layers className="h-3 w-3" /> Containers ({page.topology?.containers?.length ?? 0})
          </div>
          <div className="space-y-0.5">
            {(page.topology?.containers ?? []).map((c) => (
              <button
                key={c.id}
                type="button"
                onClick={() => onSelect({ type: "container", id: c.id })}
                className={`flex w-full items-center justify-between rounded px-2 py-1 text-left ${
                  selected?.id === c.id
                    ? "bg-[var(--p2a-accent-bg)] font-semibold text-[var(--p2a-text)]"
                    : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
                }`}
              >
                <span className="truncate">{c.label}</span>
                <span className="ml-1 shrink-0 text-[10px] text-[var(--p2a-text-muted)]">
                  {c.kind}
                </span>
              </button>
            ))}
          </div>
        </div>

        <div>
          <div className="mb-1 flex items-center gap-1 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
            <Box className="h-3 w-3" /> Services ({page.topology?.nodes?.length ?? 0})
          </div>
          <div className="space-y-0.5">
            {(page.topology?.nodes ?? []).map((n) => (
              <button
                key={n.id}
                type="button"
                onClick={() => onSelect({ type: "node", id: n.id })}
                className={`flex w-full items-center justify-between rounded px-2 py-1 text-left ${
                  selected?.id === n.id
                    ? "bg-[var(--p2a-accent-bg)] font-semibold text-[var(--p2a-text)]"
                    : "text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
                }`}
              >
                <span className="truncate">{n.label}</span>
                <span className="ml-1 shrink-0 font-mono text-[10px] text-[var(--p2a-text-muted)]">
                  {n.catalog_ref?.slug ?? n.kind}
                </span>
              </button>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
};
