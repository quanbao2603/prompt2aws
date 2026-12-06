import React, { useEffect, useMemo, useState } from "react";
import { Layers, Plus, RefreshCw, Search, Server, X } from "lucide-react";

import type { CatalogApiPort, IconLoaderPort } from "../api/client";
import type {
  ArchitectureDocument,
  CatalogIconEntry,
  CatalogMetadataResponse,
  ResolvedTheme
} from "../api/types";
import { useAwsIcon } from "../hooks/useAwsIcon";
import type { SelectedElement } from "./canvas/ArchitectureCanvas";
import { OutlinePanel } from "./OutlinePanel";

interface CatalogSidebarProps {
  api: CatalogApiPort;
  document: ArchitectureDocument | null;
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
    <div className="p2a-card group flex items-center justify-between gap-2 rounded-md border px-2 py-1.5 hover:border-[#FF9900] hover:bg-[var(--p2a-accent-bg)]">
      <div className="flex min-w-0 items-center gap-2">
        <div
          className={`flex h-7 w-7 shrink-0 items-center justify-center rounded ${
            iconUrl ? "" : "bg-[var(--p2a-surface-chip)]"
          }`}
        >
          {iconUrl ? (
            <img src={iconUrl} alt={entry.name} className="h-7 w-7 object-contain" />
          ) : isGroup ? (
            <Layers className="h-3.5 w-3.5 text-[var(--p2a-text-secondary)]" />
          ) : (
            <Server className="h-3.5 w-3.5 text-[var(--p2a-text-secondary)]" />
          )}
        </div>
        <div className="min-w-0">
          <div className="flex items-center gap-1">
            <span className="truncate text-xs font-medium text-[var(--p2a-text)]">
              {entry.name}
            </span>
            {isGroup ? (
              <span className="p2a-badge-success shrink-0 rounded border px-1 py-0.2 text-[9px] font-semibold uppercase">
                Container
              </span>
            ) : null}
          </div>
          <div className="truncate font-mono text-[10px] text-[var(--p2a-text-muted)]">
            {entry.slug}
          </div>
        </div>
      </div>
      <button
        type="button"
        disabled={disabled}
        onClick={() => onAdd(entry)}
        title={!disabled ? `Add ${entry.name} to canvas` : "Load or create a document first"}
        className="p2a-input inline-flex h-6 w-6 shrink-0 items-center justify-center rounded border text-[var(--p2a-text-secondary)] hover:border-[#FF9900] hover:bg-[#FF9900] hover:text-white disabled:opacity-35"
      >
        <Plus className="h-3.5 w-3.5" />
      </button>
    </div>
  );
});

export const CatalogSidebar: React.FC<CatalogSidebarProps> = ({
  api,
  document,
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

  const builtinGroupEntries = useMemo<CatalogIconEntry[]>(() => {
    const builtins = catalogMetadata?.builtin_containers ?? [];
    return builtins.map((b) => ({
      id: b.id,
      kind: "group",
      name: b.name,
      slug: b.slug,
      aka: b.aka ?? null,
      asset: isDark && b.asset_dark ? b.asset_dark : b.asset,
      asset_dark: b.asset_dark ?? null
    }));
  }, [catalogMetadata, isDark]);

  const filteredItems = useMemo(() => {
    const q = query.trim().toLowerCase();
    const matchesQuery = (e: CatalogIconEntry) => {
      if (!q) return true;
      const hay = `${e.name} ${e.slug} ${e.aka ?? ""} ${e.category ?? ""}`.toLowerCase();
      return hay.includes(q);
    };

    if (kindFilter === "group") {
      const seenSlugs = new Set<string>();
      const merged: CatalogIconEntry[] = [];
      for (const preset of builtinGroupEntries) {
        if (matchesQuery(preset)) {
          merged.push(preset);
          seenSlugs.add(preset.slug.toLowerCase());
        }
      }
      for (const e of allItems) {
        if (e.kind.toLowerCase() !== "group") continue;
        if (seenSlugs.has(e.slug.toLowerCase()) || !matchesQuery(e)) continue;
        merged.push(e);
        seenSlugs.add(e.slug.toLowerCase());
      }
      return merged;
    }

    return allItems.filter((e) => {
      if (kindFilter !== "all" && e.kind.toLowerCase() !== kindFilter) return false;
      return matchesQuery(e);
    });
  }, [allItems, builtinGroupEntries, kindFilter, query]);

  const visibleItems = useMemo(
    () => filteredItems.slice(0, visibleCount),
    [filteredItems, visibleCount]
  );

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

  return (
    <div className="p2a-panel flex h-full w-full flex-col">
      <div className="flex items-center gap-1 border-b border-[var(--p2a-border)] bg-[var(--p2a-surface-subtle)] p-1">
        <button
          type="button"
          onClick={() => setTab("catalog")}
          className={`flex-1 rounded py-1.5 text-xs font-semibold transition ${
            tab === "catalog"
              ? "bg-[var(--p2a-surface)] text-[var(--p2a-text)] shadow-xs"
              : "text-[var(--p2a-text-muted)] hover:text-[var(--p2a-text)]"
          }`}
        >
          AWS Catalog
        </button>
        <button
          type="button"
          onClick={() => setTab("outline")}
          className={`flex-1 rounded py-1.5 text-xs font-semibold transition ${
            tab === "outline"
              ? "bg-[var(--p2a-surface)] text-[var(--p2a-text)] shadow-xs"
              : "text-[var(--p2a-text-muted)] hover:text-[var(--p2a-text)]"
          }`}
        >
          Outline ({(page?.topology?.containers?.length ?? 0) + (page?.topology?.nodes?.length ?? 0)})
        </button>
        {onClose ? (
          <button
            type="button"
            onClick={onClose}
            aria-label="Close left panel"
            title="Close panel"
            className="rounded p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        ) : null}
      </div>

      {tab === "catalog" ? (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="border-b border-[var(--p2a-border-subtle)] p-2">
            <div className="relative">
              <Search className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-[var(--p2a-text-muted)]" />
              <input
                type="text"
                value={query}
                onChange={(e) => {
                  setQuery(e.target.value);
                  setVisibleCount(PAGE_SIZE);
                }}
                placeholder="Search EC2, Lambda, RDS, S3..."
                className="p2a-input w-full rounded-md border py-1.5 pr-2 pl-8 text-xs placeholder:text-[var(--p2a-text-muted)]"
              />
            </div>
            <div className="mt-1.5 flex flex-wrap gap-1">
              {(
                [
                  ["all", "All"],
                  ["service", "Services"],
                  ["resource", "Resources"],
                  ["group", "Groups"]
                ] as const
              ).map(([k, label]) => (
                <button
                  key={k}
                  type="button"
                  onClick={() => {
                    setKindFilter(k);
                    setVisibleCount(PAGE_SIZE);
                  }}
                  className={`rounded px-1.5 py-0.5 text-[10px] font-medium transition ${
                    kindFilter === k
                      ? "bg-[#232F3E] text-white"
                      : "bg-[var(--p2a-surface-chip)] text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="mt-1.5 flex items-center justify-between gap-1 text-[10px] text-[var(--p2a-text-muted)]">
              <span>
                {filteredItems.length}
                {allItems.length > filteredItems.length ? ` / ${allItems.length}` : ""} icons
              </span>
              <div className="flex items-center gap-1">
                <span
                  className={`rounded border px-1.5 py-0.5 font-mono ${
                    assetMode === "with-assets" ? "p2a-badge-success" : "p2a-btn-accent"
                  }`}
                >
                  {assetMode === "with-assets" ? "AWS SVG" : assetMode}
                </span>
                {onSyncCatalog ? (
                  <button
                    type="button"
                    disabled={syncing || busy}
                    onClick={() => void handleSyncClick()}
                    title="Sync latest official AWS Architecture Icons from aws.amazon.com"
                    className="p2a-card inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 text-[10px] font-medium hover:border-[#FF9900] disabled:opacity-50"
                  >
                    <RefreshCw className={`h-2.5 w-2.5 ${syncing ? "animate-spin" : ""}`} />
                    {syncing ? "Syncing" : "Sync"}
                  </button>
                ) : null}
              </div>
            </div>
          </div>

          <div onScroll={handleScroll} className="flex-1 space-y-1 overflow-y-auto p-2">
            {pageNotFound ? (
              <div
                data-testid="catalog-page-not-found"
                className="p2a-badge-danger mb-2 rounded border px-2 py-1.5 text-[11px]"
              >
                <span className="font-mono font-semibold">PAGE_NOT_FOUND</span>: Active page "
                {activePageId}" was not found.
              </div>
            ) : null}
            {kindFilter === "group" ? (
              <form
                onSubmit={(e) => {
                  e.preventDefault();
                  const label = customGroupName.trim() || "Component Group";
                  setCustomGroupName("");
                  onAddCatalogService({
                    id: "group:component-group",
                    kind: "group",
                    name: label,
                    slug: "component-group",
                    asset: ""
                  });
                }}
                className="mb-2 rounded-lg border border-dashed border-[var(--p2a-border-strong)] bg-[var(--p2a-surface-subtle)] p-2"
              >
                <div className="mb-1 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-secondary)]">
                  Custom Group (Dashed Box)
                </div>
                <div className="flex items-center gap-1">
                  <input
                    type="text"
                    value={customGroupName}
                    onChange={(e) => setCustomGroupName(e.target.value)}
                    placeholder="e.g. Web UI component..."
                    aria-label="Custom group name"
                    className="p2a-input h-7 min-w-0 flex-1 rounded border px-2 text-xs placeholder:text-[var(--p2a-text-muted)]"
                  />
                  <button
                    type="submit"
                    disabled={busy || !document || pageNotFound}
                    className="inline-flex h-7 shrink-0 items-center gap-1 rounded bg-[#232F3E] px-2 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
                  >
                    <Plus className="h-3 w-3" />
                    <span>Add</span>
                  </button>
                </div>
              </form>
            ) : null}

            {visibleItems.map((entry) => (
              <CatalogRow
                key={entry.id}
                iconLoader={api}
                entry={entry}
                assetPath={assetMode === "with-assets" && entry.asset ? entry.asset : null}
                catalogRevision={catalogRevision}
                disabled={!document || pageNotFound || busy}
                onAdd={onAddCatalogService}
              />
            ))}

            {visibleCount < filteredItems.length ? (
              <button
                type="button"
                onClick={() =>
                  setVisibleCount((prev) => Math.min(prev + PAGE_SIZE, filteredItems.length))
                }
                className="p2a-card w-full rounded border py-1.5 text-[11px] font-medium text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)]"
              >
                Load more ({filteredItems.length - visibleCount} remaining)
              </button>
            ) : null}
          </div>
        </div>
      ) : pageNotFound ? (
        <div
          data-testid="outline-page-not-found"
          className="flex-1 overflow-y-auto p-3 text-center text-xs text-[var(--p2a-text-muted)]"
        >
          <p className="font-mono font-semibold text-amber-600">PAGE_NOT_FOUND</p>
          <p className="mt-1">Active page "{activePageId}" was not found in this document.</p>
        </div>
      ) : (
        <OutlinePanel page={page} selected={selected} onSelect={onSelect} />
      )}
    </div>
  );
};
