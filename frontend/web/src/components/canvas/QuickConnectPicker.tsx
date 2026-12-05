import React, { useEffect, useMemo, useRef, useState } from "react";
import { Search, Server, X } from "lucide-react";

import type { CatalogApiPort, IconLoaderPort } from "../../api/client";
import type { CatalogIconEntry, CatalogMetadataResponse } from "../../api/types";
import {
  buildServiceMetadataIndex,
  formatShortServiceLabel,
  type QuickConnectDirection
} from "../../canvas/layoutAdapter";
import { useAwsIcon } from "../../hooks/useAwsIcon";
import { useOutsideClick } from "../../hooks/useOutsideClick";

export interface QuickConnectAnchor {
  sourceNodeId: string;
  direction: QuickConnectDirection;
  x: number;
  y: number;
}

interface QuickConnectPickerProps {
  api: CatalogApiPort;
  catalogEntries: CatalogIconEntry[];
  catalogMetadata?: CatalogMetadataResponse | null;
  anchor: QuickConnectAnchor;
  containerSize: { width: number; height: number };
  onSelect: (entry: CatalogIconEntry) => void;
  onClose: () => void;
}

const PICKER_WIDTH = 276;
const PICKER_HEIGHT = 348;

const ServiceGridTile: React.FC<{
  iconLoader: IconLoaderPort;
  entry: CatalogIconEntry;
  shortLabel: string;
  onSelect: (entry: CatalogIconEntry) => void;
}> = ({ iconLoader, entry, shortLabel, onSelect }) => {
  const iconUrl = useAwsIcon(iconLoader, entry.asset);

  return (
    <button
      type="button"
      title={entry.name}
      onClick={() => onSelect(entry)}
      className="flex flex-col items-center gap-1.5 rounded-lg px-1.5 py-2 text-center text-[var(--p2a-text)] transition-colors hover:bg-[var(--p2a-surface-hover)]"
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
          <div className="p2a-card flex h-9 w-9 items-center justify-center rounded-md border text-[var(--p2a-text-muted)]">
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
  catalogMetadata = null,
  anchor,
  containerSize,
  onSelect,
  onClose
}) => {
  const [query, setQuery] = useState("");
  const [remoteEntries, setRemoteEntries] = useState<CatalogIconEntry[] | null>(null);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    inputRef.current?.focus();
  }, []);

  useOutsideClick(panelRef, true, onClose);

  useEffect(() => {
    if (catalogEntries.length > 0) return;
    let active = true;
    void api
      .searchCatalog("", 400)
      .then((res) => {
        if (active) setRemoteEntries(res.results);
      })
      .catch(() => {
        if (active) setRemoteEntries([]);
      });
    return () => {
      active = false;
    };
  }, [api, catalogEntries.length]);

  const pool = useMemo(() => {
    const src = catalogEntries.length > 0 ? catalogEntries : remoteEntries ?? [];
    return src.filter((item) => item.kind.toLowerCase() !== "group");
  }, [catalogEntries, remoteEntries]);

  const metadataIndex = useMemo(
    () => buildServiceMetadataIndex(catalogMetadata),
    [catalogMetadata]
  );

  const visibleItems = useMemo(() => {
    const labelFor = (entry: CatalogIconEntry) => {
      const meta =
        metadataIndex.get(entry.id.toLowerCase()) ??
        metadataIndex.get(entry.slug.toLowerCase()) ??
        metadataIndex.get(entry.name.toLowerCase());
      return formatShortServiceLabel(entry.name, meta?.short_label);
    };

    const q = query.trim().toLowerCase();
    if (q) {
      return pool
        .filter((item) => {
          const hay =
            `${item.name} ${item.slug} ${item.aka ?? ""} ${item.category ?? ""}`.toLowerCase();
          return hay.includes(q);
        })
        .slice(0, 48)
        .map((entry) => ({ entry, shortLabel: labelFor(entry) }));
    }

    const picked: Array<{ entry: CatalogIconEntry; shortLabel: string }> = [];
    const seen = new Set<string>();
    const preferredSlugs = catalogMetadata?.quick_connect_slugs ?? [];

    for (const slug of preferredSlugs) {
      const lower = slug.toLowerCase();
      const found =
        pool.find((e) => e.slug.toLowerCase() === lower) ??
        pool.find((e) => e.slug.toLowerCase().includes(lower) && e.kind.toLowerCase() === "service") ??
        pool.find((e) => e.slug.toLowerCase().includes(lower));
      if (found && !seen.has(found.id)) {
        seen.add(found.id);
        picked.push({ entry: found, shortLabel: labelFor(found) });
      }
    }

    if (picked.length < 36) {
      for (const item of pool) {
        if (seen.has(item.id) || item.kind.toLowerCase() !== "service") continue;
        seen.add(item.id);
        picked.push({ entry: item, shortLabel: labelFor(item) });
        if (picked.length >= 36) break;
      }
    }
    return picked;
  }, [pool, query, catalogMetadata, metadataIndex]);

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

  return (
    <div
      ref={panelRef}
      role="dialog"
      aria-label="Quick connect AWS service"
      data-testid="quick-connect-picker"
      style={{ left, top, width: PICKER_WIDTH }}
      className="p2a-drawer absolute z-[950] overflow-hidden rounded-xl border shadow-2xl backdrop-blur-sm"
    >
      <div className="flex items-center gap-2 border-b border-[var(--p2a-border)] px-3 py-2.5">
        <Search className="h-4 w-4 shrink-0 text-[var(--p2a-text-muted)]" />
        <input
          ref={inputRef}
          type="text"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Search service..."
          aria-label="Search service to connect"
          className="min-w-0 flex-1 bg-transparent text-xs text-[var(--p2a-text)] placeholder:text-[var(--p2a-text-muted)] focus:outline-none"
        />
        <button
          type="button"
          aria-label="Close service picker"
          onClick={onClose}
          className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>

      <div className="grid max-h-[296px] grid-cols-3 gap-1 overflow-y-auto p-2">
        {visibleItems.length === 0 ? (
          <div className="col-span-3 py-8 text-center text-xs text-[var(--p2a-text-muted)]">
            No matching AWS services.
          </div>
        ) : (
          visibleItems.map(({ entry, shortLabel }) => (
            <ServiceGridTile
              key={entry.id}
              iconLoader={api}
              entry={entry}
              shortLabel={shortLabel}
              onSelect={onSelect}
            />
          ))
        )}
      </div>
    </div>
  );
};

export default QuickConnectPicker;
