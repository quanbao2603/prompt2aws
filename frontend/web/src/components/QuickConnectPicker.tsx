import React, { useEffect, useMemo, useRef, useState } from "react";
import { Search, Server, X } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type { CatalogIconEntry, ThemePreset } from "../api/types";
import {
  formatShortServiceLabel,
  QUICK_CONNECT_POPULAR_SLUGS
} from "../canvas/awsServiceInfo";
import type { QuickConnectDirection } from "../canvas/layoutAdapter";

export interface QuickConnectAnchor {
  sourceNodeId: string;
  direction: QuickConnectDirection;
  /** Offset relative to the canvas container's top-left corner. */
  x: number;
  y: number;
}

interface QuickConnectPickerProps {
  api: LocalCanvasApiClient;
  catalogEntries: CatalogIconEntry[];
  theme: ThemePreset;
  anchor: QuickConnectAnchor;
  containerSize: { width: number; height: number };
  onSelect: (entry: CatalogIconEntry) => void;
  onClose: () => void;
}

const PICKER_WIDTH = 276;
const PICKER_HEIGHT = 348;

const ServiceGridTile: React.FC<{
  api: LocalCanvasApiClient;
  entry: CatalogIconEntry;
  shortLabel: string;
  isDark: boolean;
  onSelect: (entry: CatalogIconEntry) => void;
}> = ({ api, entry, shortLabel, isDark, onSelect }) => {
  const [iconUrl, setIconUrl] = useState<string | null>(null);

  useEffect(() => {
    let mounted = true;
    if (entry.asset) {
      void api.fetchIconDataUrl(entry.asset).then((url) => {
        if (mounted) setIconUrl(url);
      });
    } else {
      setIconUrl(null);
    }
    return () => {
      mounted = false;
    };
  }, [api, entry.asset]);

  return (
    <button
      type="button"
      title={entry.name}
      onClick={() => onSelect(entry)}
      className={`flex flex-col items-center gap-1.5 rounded-lg px-1.5 py-2 text-center transition-colors ${
        isDark
          ? "text-slate-200 hover:bg-slate-800/90 hover:text-white"
          : "text-slate-800 hover:bg-slate-100 hover:text-slate-950"
      }`}
    >
      <div className="flex h-9 w-9 shrink-0 items-center justify-center">
        {iconUrl ? (
          <img
            src={iconUrl}
            alt={entry.name}
            className="h-9 w-9 object-contain"
            draggable={false}
          />
        ) : (
          <div
            className={`flex h-9 w-9 items-center justify-center rounded-md border ${
              isDark
                ? "border-slate-700 bg-slate-800 text-slate-300"
                : "border-slate-200 bg-slate-100 text-slate-600"
            }`}
          >
            <Server className="h-4 w-4" />
          </div>
        )}
      </div>
      <span className="line-clamp-2 w-full break-words text-[11px] font-medium leading-tight">
        {shortLabel}
      </span>
    </button>
  );
};

export const QuickConnectPicker: React.FC<QuickConnectPickerProps> = ({
  api,
  catalogEntries,
  theme,
  anchor,
  containerSize,
  onSelect,
  onClose
}) => {
  const [query, setQuery] = useState("");
  const [remoteEntries, setRemoteEntries] = useState<CatalogIconEntry[] | null>(null);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  // Fallback fetch if catalogEntries hasn't hydrated yet.
  useEffect(() => {
    if (catalogEntries.length > 0) return;
    let mounted = true;
    void api
      .searchCatalog("", 400)
      .then((res) => {
        if (mounted) setRemoteEntries(res.results);
      })
      .catch(() => {
        if (mounted) setRemoteEntries([]);
      });
    return () => {
      mounted = false;
    };
  }, [api, catalogEntries.length]);

  useEffect(() => {
    inputRef.current?.focus();
    const onMouseDown = (ev: MouseEvent) => {
      if (panelRef.current && !panelRef.current.contains(ev.target as Node)) {
        onClose();
      }
    };
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.stopPropagation();
        onClose();
      }
    };
    document.addEventListener("mousedown", onMouseDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onMouseDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  const pool = useMemo(() => {
    const src = catalogEntries.length > 0 ? catalogEntries : remoteEntries ?? [];
    return src.filter((item) => item.kind.toLowerCase() !== "group");
  }, [catalogEntries, remoteEntries]);

  const visibleItems = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (q) {
      return pool
        .filter((item) => {
          const hay = `${item.name} ${item.slug} ${item.aka ?? ""} ${item.category ?? ""}`.toLowerCase();
          return hay.includes(q);
        })
        .slice(0, 48)
        .map((entry) => ({
          entry,
          shortLabel: formatShortServiceLabel(entry.name)
        }));
    }

    // Empty query: show curated popular AWS services first, then remaining services.
    const picked: Array<{ entry: CatalogIconEntry; shortLabel: string }> = [];
    const seen = new Set<string>();
    for (const pop of QUICK_CONNECT_POPULAR_SLUGS) {
      const found =
        pool.find((e) => e.slug.toLowerCase() === pop.match) ??
        pool.find((e) => e.slug.toLowerCase().includes(pop.match) && e.kind.toLowerCase() === "service") ??
        pool.find((e) => e.slug.toLowerCase().includes(pop.match));
      if (found && !seen.has(found.id)) {
        seen.add(found.id);
        picked.push({ entry: found, shortLabel: pop.shortLabel });
      }
    }
    if (picked.length < 36) {
      for (const item of pool) {
        if (seen.has(item.id)) continue;
        if (item.kind.toLowerCase() !== "service") continue;
        seen.add(item.id);
        picked.push({ entry: item, shortLabel: formatShortServiceLabel(item.name) });
        if (picked.length >= 36) break;
      }
    }
    return picked;
  }, [pool, query]);

  // Compute clamped position next to the clicked '+' handle.
  const margin = 12;
  let left = anchor.x + 14;
  let top = anchor.y - 32;
  if (anchor.direction === "left") {
    left = anchor.x - PICKER_WIDTH - 14;
  } else if (anchor.direction === "top") {
    left = anchor.x - PICKER_WIDTH / 2;
    top = anchor.y - PICKER_HEIGHT - 14;
  } else if (anchor.direction === "bottom") {
    left = anchor.x - PICKER_WIDTH / 2;
    top = anchor.y + 14;
  }
  const maxLeft = Math.max(margin, containerSize.width - PICKER_WIDTH - margin);
  const maxTop = Math.max(margin, containerSize.height - PICKER_HEIGHT - margin);
  left = Math.min(Math.max(margin, left), maxLeft);
  top = Math.min(Math.max(margin, top), maxTop);

  const isDark = theme !== "light";

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label="Quick connect AWS service"
      data-testid="quick-connect-picker"
      style={{ left, top, width: PICKER_WIDTH }}
      className={`absolute z-[950] overflow-hidden rounded-xl border shadow-2xl backdrop-blur-sm ${
        isDark
          ? "border-slate-700/90 bg-[#091220]/96 text-slate-100"
          : "border-slate-200 bg-white/98 text-slate-900"
      }`}
    >
      <div
        className={`flex items-center gap-2 border-b px-3 py-2.5 ${
          isDark ? "border-slate-700/80" : "border-slate-200"
        }`}
      >
        <Search className={`h-4 w-4 shrink-0 ${isDark ? "text-slate-400" : "text-slate-500"}`} />
        <input
          ref={inputRef}
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search service..."
          aria-label="Search service to connect"
          className={`min-w-0 flex-1 bg-transparent text-xs focus:outline-none ${
            isDark
              ? "text-slate-100 placeholder:text-slate-400"
              : "text-slate-900 placeholder:text-slate-400"
          }`}
        />
        <button
          type="button"
          aria-label="Close service picker"
          onClick={onClose}
          className={`inline-flex h-5 w-5 shrink-0 items-center justify-center rounded ${
            isDark
              ? "text-slate-400 hover:bg-slate-800 hover:text-slate-100"
              : "text-slate-500 hover:bg-slate-100 hover:text-slate-900"
          }`}
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="grid max-h-[296px] grid-cols-3 gap-1 overflow-y-auto p-2">
        {visibleItems.length === 0 ? (
          <div className="col-span-3 py-8 text-center text-xs text-slate-400">
            No matching AWS services.
          </div>
        ) : (
          visibleItems.map(({ entry, shortLabel }) => (
            <ServiceGridTile
              key={entry.id}
              api={api}
              entry={entry}
              shortLabel={shortLabel}
              isDark={isDark}
              onSelect={onSelect}
            />
          ))
        )}
      </div>
    </div>
  );
};

export default QuickConnectPicker;
