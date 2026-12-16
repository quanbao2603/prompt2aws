import React, { useEffect, useMemo, useState } from "react";

import { IcoLayers, IcoPlus, IcoRefresh, IcoSearch, IcoServer, IcoX } from "./SvgIcon";

import type { CatalogApiPort, IconLoaderPort } from "../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  LayoutResult,
  ResolvedTheme
} from "../api/types";
import { CATALOG_DRAG_MIME } from "../canvas/viewportInteraction";
import { useAwsIcon } from "../hooks/useAwsIcon";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import { OutlinePanel } from "./OutlinePanel";

interface CatalogSidebarProps {
  api: CatalogApiPort;
  document: ArchitectureDocument | null;
  layout?: LayoutResult | null;
  activePageId?: string;
  selected: SelectedElement | null;
  busy: boolean;
  resolvedTheme: ResolvedTheme;
  catalogEntries?: CatalogIconEntry[];
  catalogMetadata?: CatalogMetadataResponse | null;
  catalogMode?: string;
  catalogRevision?: number;
  activeTab?: "catalog" | "outline";
  onTabChange?: (tab: "catalog" | "outline") => void;
  onClose?: () => void;
  onAddCatalogService: (entry: CatalogIconEntry) => void;
  onSelect: (sel: SelectedElement) => void;
  onFocusPoint?: (x: number, y: number) => void;
  onSyncCatalog?: () => Promise<void>;
}

type KindFilter = "all" | "service" | "resource" | "group" | "category";

const PAGE_SIZE = 60;

const CatalogRow: React.FC<{
  iconLoader: IconLoaderPort;
  entry: CatalogIconEntry;
  assetPath: string | null;
  catalogRevision: number;
  disabled: boolean;
  onAdd: (entry: CatalogIconEntry) => void;
}> = React.memo(({ iconLoader, entry, assetPath, catalogRevision, disabled, onAdd }) => {
  const iconUrl = useAwsIcon(iconLoader, assetPath, catalogRevision);
  const isGroup = entry.kind.toLowerCase() === "group";

  return (
    <div
      draggable={!disabled}
      onDragStart={(e) => {
        if (disabled) return;
        e.dataTransfer.setData(CATALOG_DRAG_MIME, JSON.stringify(entry));
        e.dataTransfer.effectAllowed = "copy";
      }}
      data-testid={`catalog-row-${entry.slug}`}
      className={`p2a-card group flex items-center justify-between gap-2 rounded-md border px-2 py-1.5 p2a-hb-aws p2a-hacc ${!disabled ? "cursor-grab active:cursor-grabbing" : ""}`}
    >
      <div className="flex min-w-0 items-center gap-2">
        <div
          className={`flex h-7 w-7 shrink-0 items-center justify-center rounded ${
            iconUrl ? "" : "p2a-bg-ch"
          }`}
        >
          {iconUrl ? (
            <img src={iconUrl} alt={entry.name} className="h-7 w-7 object-contain" />
          ) : isGroup ? (
            <IcoLayers className="h-3.5 w-3.5 p2a-sub" />
          ) : (
            <IcoServer className="h-3.5 w-3.5 p2a-sub" />
          )}
        </div>
        <div className="min-w-0">
          <div className="flex items-center gap-1">
            <span className="truncate text-xs font-medium p2a-txt">
              {entry.name}
            </span>
            {isGroup ? (
              <span className="p2a-badge-success shrink-0 rounded border px-1 py-0.5 p2a-xs font-semibold uppercase">
                Container
              </span>
            ) : null}
          </div>
          <div className="truncate font-mono p2a-xs p2a-muted">
            {entry.slug}
          </div>
        </div>
      </div>
      <button
        type="button"
        disabled={disabled}
        onClick={() => onAdd(entry)}
        aria-label={`Add ${entry.name} to canvas`}
        className="p2a-ibtn p2a-input border p2a-hb-aws"
      >
        <IcoPlus className="h-3.5 w-3.5" />
      </button>
    </div>
  );
});

export const CatalogSidebar: React.FC<CatalogSidebarProps> = ({
  api,
  document,
  layout = null,
  activePageId,
  selected,
  busy,
  resolvedTheme,
  catalogEntries = [],
  catalogMetadata = null,
  catalogMode = "metadata-only",
  catalogRevision = 0,
  activeTab,
  onTabChange,
  onClose,
  onAddCatalogService,
  onSelect,
  onFocusPoint,
  onSyncCatalog
}) => {
  const [internalTab, setInternalTab] = useState<"catalog" | "outline">("catalog");
  const tab = activeTab ?? internalTab;
  const setTab = (next: "catalog" | "outline") => {
    setInternalTab(next);
    onTabChange?.(next);
  };

  const [query, setQuery] = useState("");
  const [customGroupName, setCustomGroupName] = useState("");
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [fallbackEntries, setFallbackEntries] = useState<CatalogIconEntry[]>([]);
  const [fallbackAssetMode, setFallbackAssetMode] = useState<string | null>(null);
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);
  const [syncing, setSyncing] = useState(false);

  // Reuse hydrated `catalogEntries` from props instead of calling `searchCatalog("", 1000)` on open (`P2-3`).
  useEffect(() => {
    if (catalogEntries.length > 0) return undefined;
    let active = true;
    void api
      .searchCatalog("", 1000)
      .then((res) => {
        if (!active) return;
        setFallbackEntries(res.results);
        setFallbackAssetMode(res.asset_mode);
      })
      .catch(() => {
        if (active) setFallbackEntries([]);
      });
    return () => {
      active = false;
    };
  }, [api, catalogEntries.length, catalogRevision]);

  const allItems = catalogEntries.length > 0 ? catalogEntries : fallbackEntries;
  const assetMode = fallbackAssetMode ?? catalogMode;
  const isDark = resolvedTheme === "dark";

  const builtinGroupEntries = useMemo<CatalogIconEntry[]>(
    () =>
      (catalogMetadata?.builtin_containers ?? []).map((b) => ({
        id: b.id,
        kind: "group",
        name: b.name,
        slug: b.slug,
        aka: b.aka ?? null,
        asset: isDark && b.asset_dark ? b.asset_dark : b.asset,
        asset_dark: b.asset_dark ?? null
      })),
    [catalogMetadata?.builtin_containers, isDark]
  );

  const filteredItems = useMemo(() => {
    const q = query.trim().toLowerCase();
    const match = (e: CatalogIconEntry) =>
      !q || `${e.name} ${e.slug} ${e.aka ?? ""} ${e.category ?? ""}`.toLowerCase().includes(q);
    if (kindFilter !== "group") {
      return allItems.filter((e) => (kindFilter === "all" || e.kind.toLowerCase() === kindFilter) && match(e));
    }
    const seen = new Set<string>();
    return [...builtinGroupEntries, ...allItems.filter((e) => e.kind.toLowerCase() === "group")].filter((e) => {
      const k = e.slug.toLowerCase();
      if (seen.has(k) || !match(e)) return false;
      seen.add(k);
      return true;
    });
  }, [allItems, builtinGroupEntries, kindFilter, query]);

  const visibleItems = filteredItems.slice(0, visibleCount);

  const handleScroll = (ev: React.UIEvent<HTMLDivElement>) => {
    const el = ev.currentTarget;
    if (el.scrollTop + el.clientHeight >= el.scrollHeight - 240) {
      setVisibleCount((prev) =>
        prev < filteredItems.length ? Math.min(prev + PAGE_SIZE, filteredItems.length) : prev
      );
    }
  };

  const handleSyncClick = async () => {
    if (!onSyncCatalog || syncing) return;
    setSyncing(true);
    try {
      await onSyncCatalog();
    } finally {
      setSyncing(false);
    }
  };

  const page =
    document?.pages?.find((p) => p.id === activePageId) ??
    (!activePageId ? document?.pages?.[0] ?? null : null);
  const pageNotFound = Boolean(document && activePageId && !page);

  const pageNotFoundNotice = pageNotFound ? (
    <div data-testid="catalog-page-not-found" className="p2a-badge-danger mb-2 rounded border px-2 py-1.5 p2a-sm">
      <span className="font-mono font-semibold">PAGE_NOT_FOUND</span>: Page "{activePageId}" not found.
    </div>
  ) : null;

  return (
    <div className="p2a-panel flex h-full w-full flex-col">
      <div className="flex items-center gap-1 border-b p2a-bdr p2a-bg-s p-1">
        {(["catalog", "outline"] as const).map((t) => (
          <button
            key={t}
            type="button"
            data-testid={`panel-tab-${t}`}
            onClick={() => setTab(t)}
            className={`p2a-tr inline-flex flex-1 items-center justify-center gap-1.5 rounded py-1.5 text-xs font-semibold ${tab === t ? "p2a-panel" : "p2a-muted p2a-htxt"}`}
          >
            {t === "catalog" ? <IcoServer className="h-3.5 w-3.5" /> : <IcoLayers className="h-3.5 w-3.5" />}
            {t === "catalog" ? "AWS Catalog" : `Outline (${(page?.topology?.containers?.length ?? 0) + (page?.topology?.nodes?.length ?? 0)})`}
          </button>
        ))}
        {onClose ? <button type="button" onClick={onClose} aria-label="Close left panel" className="p2a-close"><IcoX className="h-3.5 w-3.5" /></button> : null}
      </div>

      {tab === "catalog" ? (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="border-b p2a-bdr-s p-2">
            <div className="relative">
              <IcoSearch className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 p2a-muted" />
              <input type="text" value={query} onChange={(e) => { setQuery(e.target.value); setVisibleCount(PAGE_SIZE); }} placeholder="Search EC2, Lambda, RDS, S3..." className="p2a-input w-full rounded-md border py-1.5 pr-2 pl-8 text-xs" />
            </div>
            <div className="mt-1.5 flex flex-wrap gap-1">
              {(["all", "service", "resource", "group"] as const).map((k) => (
                <button key={k} type="button" onClick={() => { setKindFilter(k); setVisibleCount(PAGE_SIZE); }} className={`rounded px-1.5 py-0.5 p2a-xs font-medium ${kindFilter === k ? "p2a-navy" : "p2a-bg-ch p2a-sub"}`}>
                  {k === "all" ? "All" : `${k[0].toUpperCase()}${k.slice(1)}s`}
                </button>
              ))}
            </div>
            <div className="mt-1.5 flex items-center justify-between gap-1 p2a-xs p2a-muted">
              <span>{filteredItems.length}{allItems.length > filteredItems.length ? ` / ${allItems.length}` : ""} icons</span>
              <div className="flex items-center gap-1">
                <span className={`rounded border px-1.5 py-0.5 font-mono ${assetMode === "with-assets" ? "p2a-badge-success" : "p2a-btn-accent"}`}>
                  {assetMode === "with-assets" ? "AWS SVG" : assetMode}
                </span>
                {onSyncCatalog ? (
                  <button type="button" disabled={syncing || busy} onClick={() => void handleSyncClick()} className="p2a-card p2a-ib px-1.5 py-0.5 p2a-xs font-medium">
                    <IcoRefresh className={`h-2.5 w-2.5 ${syncing ? "animate-spin" : ""}`} />
                    {syncing ? "Syncing" : "Sync"}
                  </button>
                ) : null}
              </div>
            </div>
          </div>

      <div onScroll={handleScroll} className="p2a-s1 flex-1 overflow-y-auto p-2">
        {pageNotFoundNotice}
        {kindFilter === "group" ? (
          <form
            onSubmit={(e) => {
              e.preventDefault();
              onAddCatalogService({ id: "group:component-group", kind: "group", name: customGroupName.trim() || "Component Group", slug: "component-group", asset: "" });
              setCustomGroupName("");
            }}
            className="mb-2 rounded-lg border border-dashed p2a-bdr-st p2a-bg-s p-2"
          >
            <div className="p2a-sub mb-1 p2a-xs font-bold uppercase">Custom Group</div>
            <div className="flex items-center gap-1">
              <input type="text" value={customGroupName} onChange={(e) => setCustomGroupName(e.target.value)} placeholder="Group name..." aria-label="Custom group name" className="p2a-input h-7 min-w-0 flex-1 rounded border px-2 text-xs" />
              <button type="submit" disabled={busy || !document || pageNotFound} className="p2a-btn-navy h-7 shrink-0 p2a-sm"><IcoPlus className="h-3 w-3" /> Add</button>
            </div>
          </form>
        ) : null}

        {visibleItems.map((entry) => (
          <CatalogRow key={entry.id} iconLoader={api} entry={entry} assetPath={assetMode === "with-assets" && entry.asset ? entry.asset : null} catalogRevision={catalogRevision} disabled={!document || pageNotFound || busy} onAdd={onAddCatalogService} />
        ))}

        {visibleCount < filteredItems.length ? (
          <button type="button" onClick={() => setVisibleCount((prev) => Math.min(prev + PAGE_SIZE, filteredItems.length))} className="p2a-card p2a-sub w-full rounded border py-1.5 p2a-sm font-medium">
            Load more ({filteredItems.length - visibleCount})
          </button>
        ) : null}
      </div>
        </div>
      ) : pageNotFound ? (
        <div data-testid="outline-page-not-found" className="flex-1 overflow-y-auto p-3 text-xs">
          {pageNotFoundNotice}
        </div>
      ) : (
        <OutlinePanel page={page} layout={layout} selected={selected} onSelect={onSelect} onFocusPoint={onFocusPoint} />
      )}
    </div>
  );
};
