import React, { useEffect, useMemo, useState } from "react";
import { Box, Layers, Plus, RefreshCw, Search, Server, X } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, CatalogIconEntry } from "../api/types";
import type { SelectedElement } from "./ArchitectureCanvas";

interface CatalogSidebarProps {
  api: LocalCanvasApiClient;
  document: ArchitectureDocument | null;
  selected: SelectedElement | null;
  busy: boolean;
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

/** Canonical AWS Container/Boundary presets always available under the Groups filter. */
const BUILTIN_AWS_CONTAINERS: CatalogIconEntry[] = [
  {
    id: "group:component-group",
    kind: "group",
    name: "Component Group",
    slug: "component-group",
    aka: "custom dashed group box",
    asset: ""
  },
  {
    id: "group:aws-cloud",
    kind: "group",
    name: "AWS Cloud",
    slug: "aws-cloud",
    asset: "icons/groups/aws-cloud-logo.svg"
  },
  {
    id: "group:aws-account",
    kind: "group",
    name: "AWS Account",
    slug: "aws-account",
    asset: "icons/groups/aws-account.svg"
  },
  {
    id: "group:region",
    kind: "group",
    name: "AWS Region",
    slug: "region",
    asset: "icons/groups/region.svg"
  },
  {
    id: "group:virtual-private-cloud-vpc",
    kind: "group",
    name: "VPC",
    slug: "virtual-private-cloud-vpc",
    asset: "icons/groups/virtual-private-cloud-vpc.svg"
  },
  {
    id: "group:availability-zone",
    kind: "group",
    name: "Availability Zone",
    slug: "availability-zone",
    asset: ""
  },
  {
    id: "group:public-subnet",
    kind: "group",
    name: "Public Subnet",
    slug: "public-subnet",
    asset: "icons/groups/public-subnet.svg"
  },
  {
    id: "group:private-subnet",
    kind: "group",
    name: "Private Subnet",
    slug: "private-subnet",
    asset: "icons/groups/private-subnet.svg"
  },
  {
    id: "group:security-group",
    kind: "group",
    name: "Security Group",
    slug: "security-group",
    asset: ""
  },
  {
    id: "group:auto-scaling-group",
    kind: "group",
    name: "Auto Scaling Group",
    slug: "auto-scaling-group",
    asset: "icons/groups/auto-scaling-group.svg"
  }
];

export const CatalogSidebar: React.FC<CatalogSidebarProps> = ({
  api,
  document,
  selected,
  busy,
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
  const [items, setItems] = useState<CatalogIconEntry[]>([]);
  const [visibleCount, setVisibleCount] = useState(PAGE_SIZE);
  const [assetMode, setAssetMode] = useState("metadata-only");
  const [totalIcons, setTotalIcons] = useState<number>(0);
  const [releaseDate, setReleaseDate] = useState<string | null>(null);
  const [syncing, setSyncing] = useState(false);
  const [iconUrls, setIconUrls] = useState<Record<string, string>>({});

  useEffect(() => {
    let active = true;
    const handle = setTimeout(() => {
      void api
        .searchCatalog(query.trim(), 1000)
        .then((res) => {
          if (!active) return;
          setItems(res.results);
          setVisibleCount(PAGE_SIZE);
          setAssetMode(res.asset_mode);
          setTotalIcons(res.total_icons ?? res.results.length);
          setReleaseDate(res.release_date ?? null);
        })
        .catch(() => {
          if (active) setItems([]);
        });
    }, 100);

    return () => {
      active = false;
      clearTimeout(handle);
    };
  }, [api, query, catalogRevision]);

  const filteredItems = useMemo(() => {
    if (kindFilter === "group") {
      const q = query.trim().toLowerCase();
      const seenSlugs = new Set<string>();
      const merged: CatalogIconEntry[] = [];
      for (const preset of BUILTIN_AWS_CONTAINERS) {
        if (
          !q ||
          preset.name.toLowerCase().includes(q) ||
          preset.slug.toLowerCase().includes(q) ||
          (preset.aka?.toLowerCase().includes(q) ?? false)
        ) {
          merged.push(preset);
          seenSlugs.add(preset.slug.toLowerCase());
        }
      }
      for (const e of items) {
        if (e.kind.toLowerCase() !== "group") continue;
        if (seenSlugs.has(e.slug.toLowerCase())) continue;
        merged.push(e);
        seenSlugs.add(e.slug.toLowerCase());
      }
      return merged;
    }
    if (kindFilter === "all") return items;
    return items.filter((e) => e.kind.toLowerCase() === kindFilter);
  }, [items, kindFilter, query]);

  const visibleItems = useMemo(
    () => filteredItems.slice(0, visibleCount),
    [filteredItems, visibleCount]
  );

  // Lazily fetch AWS SVG icons for currently rendered rows (backed by client iconCache).
  useEffect(() => {
    if (assetMode !== "with-assets") return;
    let active = true;
    for (const entry of visibleItems) {
      if (!entry.asset || iconUrls[entry.asset]) continue;
      void api.fetchIconDataUrl(entry.asset).then((url) => {
        if (active && url) {
          setIconUrls((prev) =>
            prev[entry.asset] === url ? prev : { ...prev, [entry.asset]: url }
          );
        }
      });
    }
    return () => {
      active = false;
    };
  }, [api, assetMode, visibleItems, iconUrls]);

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
      setIconUrls({});
      await onSyncCatalog();
    } finally {
      setSyncing(false);
    }
  };

  const page = document?.pages[0] ?? null;

  return (
    <div className="flex h-full w-full flex-col bg-white">
      <div className="flex items-center gap-1 border-b border-slate-200 bg-slate-50 p-1">
        <button
          type="button"
          onClick={() => setTab("catalog")}
          className={`flex-1 rounded py-1.5 text-xs font-semibold transition ${
            tab === "catalog"
              ? "bg-white text-slate-900 shadow-xs"
              : "text-slate-500 hover:text-slate-800"
          }`}
        >
          AWS Catalog
        </button>
        <button
          type="button"
          onClick={() => setTab("outline")}
          className={`flex-1 rounded py-1.5 text-xs font-semibold transition ${
            tab === "outline"
              ? "bg-white text-slate-900 shadow-xs"
              : "text-slate-500 hover:text-slate-800"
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
            className="rounded p-1 text-slate-400 hover:bg-slate-200/70 hover:text-slate-700"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        ) : null}
      </div>

      {tab === "catalog" ? (
        <div className="flex min-h-0 flex-1 flex-col">
          <div className="border-b border-slate-100 p-2">
            <div className="relative">
              <Search className="pointer-events-none absolute top-2 left-2.5 h-3.5 w-3.5 text-slate-400" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Search EC2, Lambda, RDS, S3..."
                className="w-full rounded-md border border-slate-200 bg-slate-50 py-1.5 pr-2 pl-8 text-xs text-slate-800 focus:border-[#FF9900] focus:bg-white focus:outline-none"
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
                      : "bg-slate-100 text-slate-600 hover:bg-slate-200"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="mt-1.5 flex items-center justify-between gap-1 text-[10px] text-slate-500">
              <span>
                {filteredItems.length}
                {totalIcons > filteredItems.length ? ` / ${totalIcons}` : ""} icons
              </span>
              <div className="flex items-center gap-1">
                <span
                  title={releaseDate ? `Official AWS Icons release ${releaseDate}` : "Embedded metadata only"}
                  className={`rounded px-1.5 py-0.5 font-mono ${
                    assetMode === "with-assets"
                      ? "bg-emerald-50 text-emerald-700"
                      : "bg-amber-50 text-amber-800"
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
                    className="inline-flex items-center gap-0.5 rounded border border-slate-200 bg-white px-1.5 py-0.5 text-[10px] font-medium text-slate-700 hover:border-[#FF9900] hover:text-slate-900 disabled:opacity-50"
                  >
                    <RefreshCw className={`h-2.5 w-2.5 ${syncing ? "animate-spin" : ""}`} />
                    {syncing ? "Syncing" : "Sync"}
                  </button>
                ) : null}
              </div>
            </div>
          </div>

          <div
            onScroll={handleScroll}
            className="flex-1 space-y-1 overflow-y-auto p-2"
          >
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
                className="mb-2 rounded-lg border border-dashed border-slate-300 bg-slate-50/90 p-2"
              >
                <div className="mb-1 flex items-center justify-between">
                  <span className="text-[10px] font-bold uppercase tracking-wider text-slate-600">
                    Custom Group (Dashed Box)
                  </span>
                </div>
                <div className="flex items-center gap-1">
                  <input
                    type="text"
                    value={customGroupName}
                    onChange={(e) => setCustomGroupName(e.target.value)}
                    placeholder="e.g. Web UI component..."
                    aria-label="Custom group name"
                    className="h-7 min-w-0 flex-1 rounded border border-slate-200 bg-white px-2 text-xs text-slate-800 placeholder:text-slate-400 focus:border-[#FF9900] focus:outline-none"
                  />
                  <button
                    type="submit"
                    disabled={busy || !document}
                    className="inline-flex h-7 shrink-0 items-center gap-1 rounded bg-[#232F3E] px-2 text-[11px] font-semibold text-white hover:bg-slate-700 disabled:opacity-40"
                  >
                    <Plus className="h-3 w-3" />
                    <span>Add</span>
                  </button>
                </div>
              </form>
            ) : null}
            {visibleItems.map((entry) => (
              <div
                key={entry.id}
                className="group flex items-center justify-between gap-2 rounded-md border border-slate-100 bg-white px-2 py-1.5 hover:border-amber-300 hover:bg-amber-50/40"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <div
                    className={`flex h-7 w-7 shrink-0 items-center justify-center rounded ${
                      iconUrls[entry.asset] ? "" : "bg-slate-100"
                    }`}
                  >
                    {iconUrls[entry.asset] ? (
                      <img
                        src={iconUrls[entry.asset]}
                        alt={entry.name}
                        className="h-7 w-7 object-contain"
                      />
                    ) : entry.kind.toLowerCase() === "group" ? (
                      <Layers className="h-3.5 w-3.5 text-[#232F3E]" />
                    ) : (
                      <Server className="h-3.5 w-3.5 text-[#232F3E]" />
                    )}
                  </div>
                  <div className="min-w-0">
                    <div className="flex items-center gap-1">
                      <span className="truncate text-xs font-medium text-slate-800">
                        {entry.name}
                      </span>
                      {entry.kind.toLowerCase() === "group" ? (
                        <span className="shrink-0 rounded bg-emerald-50 px-1 py-0.2 text-[9px] font-semibold uppercase text-emerald-700">
                          Container
                        </span>
                      ) : null}
                    </div>
                    <div className="truncate text-[10px] font-mono text-slate-400">{entry.slug}</div>
                  </div>
                </div>
                <button
                  type="button"
                  disabled={!document || busy}
                  onClick={() => onAddCatalogService(entry)}
                  title={document ? `Add ${entry.name} to canvas` : "Load or create a document first"}
                  className="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded border border-slate-200 bg-white text-slate-600 hover:border-[#FF9900] hover:bg-[#FF9900] hover:text-white disabled:opacity-35"
                >
                  <Plus className="h-3.5 w-3.5" />
                </button>
              </div>
            ))}
            {visibleCount < filteredItems.length ? (
              <button
                type="button"
                onClick={() =>
                  setVisibleCount((prev) => Math.min(prev + PAGE_SIZE, filteredItems.length))
                }
                className="w-full rounded border border-slate-200 bg-slate-50 py-1.5 text-[11px] font-medium text-slate-600 hover:bg-slate-100"
              >
                Load more ({filteredItems.length - visibleCount} remaining)
              </button>
            ) : null}
          </div>
        </div>
      ) : (
        <div className="flex-1 overflow-y-auto p-2 text-xs">
          {!page ? (
            <p className="p-3 text-center text-slate-400">No active architecture document.</p>
          ) : (
            <div className="space-y-3">
              <div>
                <div className="mb-1 flex items-center gap-1 text-[10px] font-bold uppercase tracking-wider text-slate-400">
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
                          ? "bg-amber-100 font-semibold text-slate-900"
                          : "text-slate-700 hover:bg-slate-100"
                      }`}
                    >
                      <span className="truncate">{c.label}</span>
                      <span className="ml-1 shrink-0 text-[10px] text-slate-400">{c.kind}</span>
                    </button>
                  ))}
                </div>
              </div>

              <div>
                <div className="mb-1 flex items-center gap-1 text-[10px] font-bold uppercase tracking-wider text-slate-400">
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
                          ? "bg-amber-100 font-semibold text-slate-900"
                          : "text-slate-700 hover:bg-slate-100"
                      }`}
                    >
                      <span className="truncate">{n.label}</span>
                      <span className="ml-1 shrink-0 font-mono text-[10px] text-slate-400">
                        {n.catalog_ref?.slug ?? n.kind}
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            </div>
          )}
        </div>
      )}
    </div>
  );
};
