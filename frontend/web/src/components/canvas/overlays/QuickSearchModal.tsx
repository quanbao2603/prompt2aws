import React, { useEffect, useMemo, useRef, useState } from "react";

import { IcoSearch, IcoX } from "../../SvgIcon";

import type { ArchitectureDocument, LayoutResult } from "../../../api/types";
import type { SelectedElement } from "../../../hooks/canvas/useCanvasMutations";

export interface PaletteAction {
  id: string;
  label: string;
  meta: string;
  run: () => void;
}

export interface QuickSearchModalProps {
  open: boolean;
  document: ArchitectureDocument | null;
  activePageId: string;
  layout: LayoutResult | null;
  actions?: PaletteAction[];
  onClose: () => void;
  onSwitchPage?: (pageId: string) => Promise<void> | void;
  onSelectAndFocus: (sel: SelectedElement, center: { x: number; y: number } | null) => void;
}

interface SearchHit {
  kind: "element" | "action";
  type: "node" | "container" | "edge" | "annotation" | "action";
  id: string;
  pageId?: string;
  label: string;
  meta: string;
  haystack: string;
  center: { x: number; y: number } | null;
  run?: () => void;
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

const cCenter = (r?: { x: number; y: number; w: number; h: number }) =>
  r ? { x: r.x + r.w / 2, y: r.y + r.h / 2 } : null;

export const QuickSearchModal: React.FC<QuickSearchModalProps> = ({
  open, document, activePageId, layout, actions = [], onClose, onSwitchPage, onSelectAndFocus
}) => {
  const [query, setQuery] = useState("");
  const [activeIdx, setActiveIdx] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  const items = useMemo<SearchHit[]>(() => {
    const pages = document?.pages ?? [];
    const orderedPages = [
      ...pages.filter((p) => p.id === activePageId),
      ...pages.filter((p) => p.id !== activePageId)
    ];
    const multiPage = pages.length > 1;
    const elementHits: SearchHit[] = [];

    for (const p of orderedPages) {
      const pageTag = multiPage ? `${p.name || p.id} · ` : "";
      const pageLayout = p.id === activePageId ? layout : null;
      for (const c of p.topology?.containers ?? []) {
        elementHits.push({
          kind: "element", type: "container", id: c.id, pageId: p.id,
          label: c.label || c.id, meta: `${pageTag}${c.kind} · ${c.id}`,
          haystack: `${c.label} ${c.subtitle ?? ""} ${c.kind} ${c.id} ${p.name}`.toLowerCase(),
          center: cCenter(pageLayout?.containers?.[c.id]?.outer_rect)
        });
      }
      for (const n of p.topology?.nodes ?? []) {
        const slug = n.catalog_ref?.slug ?? n.kind;
        elementHits.push({
          kind: "element", type: "node", id: n.id, pageId: p.id,
          label: n.label || n.id, meta: `${pageTag}${slug} · ${n.id}`,
          haystack: `${n.label} ${n.subtitle ?? ""} ${slug} ${n.id} ${p.name}`.toLowerCase(),
          center: cCenter(pageLayout?.nodes?.[n.id]?.body_rect)
        });
      }
      for (const e of p.topology?.edges ?? []) {
        elementHits.push({
          kind: "element", type: "edge", id: e.id, pageId: p.id,
          label: e.label?.trim() || `${e.from} → ${e.to}`,
          meta: `${pageTag}${e.relation ?? "edge"} · ${e.from} → ${e.to}`,
          haystack: `${e.label ?? ""} ${e.relation ?? ""} ${e.from} ${e.to} ${e.id} ${p.name}`.toLowerCase(),
          center: edgeCenter(pageLayout, e.id)
        });
      }
      for (const a of p.topology?.annotations ?? []) {
        elementHits.push({
          kind: "element", type: "annotation", id: a.id, pageId: p.id,
          label: a.text || a.id, meta: `${pageTag}${a.kind} · ${a.id}`,
          haystack: `${a.text} ${a.kind} ${a.id} ${p.name}`.toLowerCase(),
          center: cCenter(pageLayout?.annotations?.[a.id]?.rect)
        });
      }
    }

    const actionHits: SearchHit[] = actions.map((a) => ({
      kind: "action", type: "action", id: a.id, label: a.label, meta: a.meta,
      haystack: `${a.label} ${a.meta} ${a.id}`.toLowerCase(),
      center: null, run: a.run
    }));

    return [...elementHits, ...actionHits];
  }, [document, activePageId, layout, actions]);

  const filtered = useMemo(() => {
    const raw = query.trim().toLowerCase();
    const actionsOnly = raw.startsWith(">");
    const q = actionsOnly ? raw.slice(1).trim() : raw;
    const pool = actionsOnly ? items.filter((it) => it.kind === "action") : items;
    return (q ? pool.filter((it) => it.haystack.includes(q)) : pool).slice(0, 35);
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
    if (hit.kind === "action" && hit.run) {
      hit.run();
      onClose();
      return;
    }
    const sel: SelectedElement = { type: hit.type as SelectedElement["type"], id: hit.id };
    if (hit.pageId && hit.pageId !== activePageId && onSwitchPage) {
      void Promise.resolve(onSwitchPage(hit.pageId)).then(() => onSelectAndFocus(sel, null));
    } else {
      onSelectAndFocus(sel, hit.center);
    }
    onClose();
  };

  return (
    <div
      data-testid="quick-search-modal"
      role="dialog"
      aria-label="Quick Search & Command Palette"
      onClick={onClose}
      className="p2a-backdrop fixed inset-0 z-50 flex items-start justify-center pt-16"
    >
      <div
        onClick={(e) => e.stopPropagation()}
        className="p2a-drawer p2a-sh w-full max-w-md overflow-hidden rounded-lg border"
      >
        <div className="flex items-center gap-2 border-b p2a-bdr px-3 py-2">
          <IcoSearch className="h-4 w-4 shrink-0 p2a-aws" />
          <input
            ref={inputRef}
            data-testid="quick-search-input"
            aria-label="Search elements across all pages or run actions"
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setActiveIdx(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "Escape") { e.preventDefault(); onClose(); }
              else if (e.key === "ArrowDown" && filtered.length) { e.preventDefault(); setActiveIdx((i) => (i + 1) % filtered.length); }
              else if (e.key === "ArrowUp" && filtered.length) { e.preventDefault(); setActiveIdx((i) => (i - 1 + filtered.length) % filtered.length); }
              else if (e.key === "Enter" && filtered[boundedIdx]) { e.preventDefault(); choose(filtered[boundedIdx]); }
            }}
            placeholder="Search pages, elements, or > actions (Ctrl+K)..."
            className="w-full bg-transparent text-xs p2a-txt focus:outline-none"
          />
          <button type="button" onClick={onClose} aria-label="Close Quick Search" className="rounded p-1 p2a-muted p2a-htxt"><IcoX className="h-3.5 w-3.5" /></button>
        </div>
        <div className="max-h-64 overflow-y-auto p-1.5">
          {!filtered.length ? (
            <div data-testid="quick-search-empty" className="px-3 py-6 text-center text-xs p2a-muted">No matching elements or actions.</div>
          ) : filtered.map((hit, idx) => (
            <button key={`${hit.type}-${hit.pageId ?? "act"}-${hit.id}`} type="button" data-testid={`quick-search-item-${hit.id}`} onClick={() => choose(hit)} className={`flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-xs ${idx === boundedIdx ? "border p2a-b-aws p2a-bg-a" : "p2a-hov"}`}>
              <div className="min-w-0">
                <div className="truncate font-semibold p2a-txt">{hit.label}</div>
                <div className="truncate p2a-xs p2a-muted">{hit.meta}</div>
              </div>
              <span className="shrink-0 rounded p2a-bg-ch px-1.5 py-0.5 p2a-xs font-medium uppercase p2a-sub">{hit.type}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
};

export default QuickSearchModal;
