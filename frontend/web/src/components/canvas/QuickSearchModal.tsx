import React, { useEffect, useMemo, useRef, useState } from "react";
import { Search, X } from "lucide-react";

import type { ArchitectureDocument, LayoutResult } from "../../api/types";
import type { SelectedElement } from "../../hooks/useCanvasMutations";

export interface QuickSearchModalProps {
  open: boolean;
  document: ArchitectureDocument | null;
  activePageId: string;
  layout: LayoutResult | null;
  onClose: () => void;
  onSelectAndFocus: (sel: SelectedElement, center: { x: number; y: number } | null) => void;
}

interface SearchHit {
  type: "node" | "container" | "edge";
  id: string;
  label: string;
  meta: string;
  haystack: string;
  center: { x: number; y: number } | null;
}

function edgeCenter(layout: LayoutResult | null, edgeId: string): { x: number; y: number } | null {
  const geom = layout?.edges?.[edgeId];
  if (!geom) return null;
  const pts = geom.points ?? [];
  if (pts.length >= 2) {
    const mid = pts[Math.floor(pts.length / 2)];
    const prev = pts[Math.floor(pts.length / 2) - 1];
    return { x: Math.round((prev.x + mid.x) / 2), y: Math.round((prev.y + mid.y) / 2) };
  }
  if (pts.length === 1) return { x: pts[0].x, y: pts[0].y };
  if (geom.label_rect) {
    return { x: geom.label_rect.x + geom.label_rect.w / 2, y: geom.label_rect.y + geom.label_rect.h / 2 };
  }
  return null;
}

export const QuickSearchModal: React.FC<QuickSearchModalProps> = ({
  open,
  document,
  activePageId,
  layout,
  onClose,
  onSelectAndFocus
}) => {
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const items = useMemo<SearchHit[]>(() => {
    const page = document?.pages.find((p) => p.id === activePageId) ?? document?.pages[0];
    if (!page) return [];
    const out: SearchHit[] = [];
    for (const c of page.topology?.containers ?? []) {
      const r = layout?.containers?.[c.id]?.outer_rect;
      out.push({
        type: "container",
        id: c.id,
        label: c.label || c.id,
        meta: `${c.kind} · ${c.id}`,
        haystack: `${c.label} ${c.subtitle ?? ""} ${c.kind} ${c.id}`.toLowerCase(),
        center: r ? { x: r.x + r.w / 2, y: r.y + r.h / 2 } : null
      });
    }
    for (const n of page.topology?.nodes ?? []) {
      const r = layout?.nodes?.[n.id]?.body_rect;
      const slug = n.catalog_ref?.slug ?? n.kind;
      out.push({
        type: "node",
        id: n.id,
        label: n.label || n.id,
        meta: `${slug} · ${n.id}`,
        haystack: `${n.label} ${n.subtitle ?? ""} ${slug} ${n.id}`.toLowerCase(),
        center: r ? { x: r.x + r.w / 2, y: r.y + r.h / 2 } : null
      });
    }
    for (const e of page.topology?.edges ?? []) {
      const lbl = e.label?.trim() || `${e.from} → ${e.to}`;
      out.push({
        type: "edge",
        id: e.id,
        label: lbl,
        meta: `${e.relation ?? "edge"} · ${e.from} → ${e.to}`,
        haystack: `${e.label ?? ""} ${e.relation ?? ""} ${e.from} ${e.to} ${e.id}`.toLowerCase(),
        center: edgeCenter(layout, e.id)
      });
    }
    return out;
  }, [document, activePageId, layout]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return (q ? items.filter((it) => it.haystack.includes(q)) : items).slice(0, 30);
  }, [items, query]);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveIdx(0);
    setTimeout(() => inputRef.current?.focus(), 0);
  }, [open]);

  if (!open) return null;
  const boundedIdx = Math.min(activeIdx, Math.max(0, filtered.length - 1));

  const choose = (hit: SearchHit) => {
    onSelectAndFocus({ type: hit.type, id: hit.id }, hit.center);
    onClose();
  };

  return (
    <div
      data-testid="quick-search-modal"
      role="dialog"
      aria-label="Quick Search"
      onClick={onClose}
      className="fixed inset-0 z-50 flex items-start justify-center bg-slate-950/60 pt-16"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="p2a-drawer w-full max-w-md overflow-hidden rounded-2xl border shadow-2xl"
      >
        <div className="flex items-center gap-2 border-b border-[var(--p2a-border)] px-3 py-2.5">
          <Search className="h-4 w-4 shrink-0 text-[#FF9900]" />
          <input
            ref={inputRef}
            data-testid="quick-search-input"
            aria-label="Search elements on active page"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                e.preventDefault();
                onClose();
              } else if (e.key === "ArrowDown" && filtered.length > 0) {
                e.preventDefault();
                setActiveIdx((i) => (i + 1) % filtered.length);
              } else if (e.key === "ArrowUp" && filtered.length > 0) {
                e.preventDefault();
                setActiveIdx((i) => (i - 1 + filtered.length) % filtered.length);
              } else if (e.key === "Enter" && filtered[boundedIdx]) {
                e.preventDefault();
                choose(filtered[boundedIdx]);
              }
            }}
            placeholder="Search nodes, containers, edges (Ctrl+K)..."
            className="w-full bg-transparent text-xs text-[var(--p2a-text)] focus:outline-none"
          />
          <button
            type="button"
            onClick={onClose}
            aria-label="Close Quick Search"
            className="rounded p-1 text-[var(--p2a-text-muted)] hover:text-[var(--p2a-text)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
        <div className="max-h-60 overflow-y-auto p-1.5">
          {filtered.length === 0 ? (
            <div data-testid="quick-search-empty" className="px-3 py-6 text-center text-xs text-[var(--p2a-text-muted)]">
              No matching nodes, containers, or edges on this page.
            </div>
          ) : (
            filtered.map((hit, idx) => (
              <button
                key={`${hit.type}-${hit.id}`}
                type="button"
                data-testid={`quick-search-item-${hit.id}`}
                onClick={() => choose(hit)}
                className={`flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs ${
                  idx === boundedIdx ? "bg-[var(--p2a-surface-active)] ring-1 ring-[#FF9900]" : "hover:bg-[var(--p2a-surface-hover)]"
                }`}
              >
                <div className="min-w-0">
                  <div className="truncate font-semibold text-[var(--p2a-text)]">{hit.label}</div>
                  <div className="truncate text-[10px] text-[var(--p2a-text-muted)]">{hit.meta}</div>
                </div>
                <span className="shrink-0 rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 text-[10px] font-medium uppercase text-[var(--p2a-text-secondary)]">
                  {hit.type}
                </span>
              </button>
            ))
          )}
        </div>
      </div>
    </div>
  );
};

export default QuickSearchModal;
