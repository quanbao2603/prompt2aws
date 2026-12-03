import React, { useEffect, useState } from "react";
import { Box, Layers, Plus, Search, Server } from "lucide-react";

import type { LocalCanvasApiClient } from "../api/client";
import type { ArchitectureDocument, CatalogIconEntry } from "../api/types";
import type { SelectedElement } from "./ArchitectureCanvas";

interface CatalogSidebarProps {
  api: LocalCanvasApiClient;
  document: ArchitectureDocument | null;
  selected: SelectedElement | null;
  busy: boolean;
  onAddCatalogService: (entry: CatalogIconEntry) => void;
  onSelect: (sel: SelectedElement) => void;
}

export const CatalogSidebar: React.FC<CatalogSidebarProps> = ({
  api,
  document,
  selected,
  busy,
  onAddCatalogService,
  onSelect
}) => {
  const [tab, setTab] = useState<"catalog" | "outline">("catalog");
  const [query, setQuery] = useState("");
  const [items, setItems] = useState<CatalogIconEntry[]>([]);
  const [assetMode, setAssetMode] = useState("metadata-only");
  const [iconUrls, setIconUrls] = useState<Record<string, string>>({});

  useEffect(() => {
    let active = true;
    const handle = setTimeout(() => {
      void api
        .searchCatalog(query.trim(), 28)
        .then((res) => {
          if (!active) return;
          setItems(res.results);
          setAssetMode(res.asset_mode);
          if (res.asset_mode === "with-assets") {
            res.results.slice(0, 16).forEach((entry) => {
              if (!entry.asset) return;
              void api.fetchIconDataUrl(entry.asset).then((url) => {
                if (active && url) {
                  setIconUrls((prev) => (prev[entry.asset] ? prev : { ...prev, [entry.asset]: url }));
                }
              });
            });
          }
        })
        .catch(() => {
          if (active) setItems([]);
        });
    }, 120);

    return () => {
      active = false;
      clearTimeout(handle);
    };
  }, [api, query]);

  const page = document?.pages[0] ?? null;

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="flex border-b border-slate-200 bg-slate-50 p-1">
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
          Outline ({(page?.topology.containers.length ?? 0) + (page?.topology.nodes.length ?? 0)})
        </button>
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
            <div className="mt-1.5 flex items-center justify-between text-[10px] text-slate-500">
              <span>{items.length} services</span>
              <span className="rounded bg-slate-100 px-1.5 py-0.5 font-mono">{assetMode}</span>
            </div>
          </div>

          <div className="flex-1 overflow-y-auto p-2 space-y-1">
            {items.map((entry) => (
              <div
                key={entry.id}
                className="group flex items-center justify-between gap-2 rounded-md border border-slate-100 bg-white px-2 py-1.5 hover:border-amber-300 hover:bg-amber-50/40"
              >
                <div className="flex min-w-0 items-center gap-2">
                  <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded bg-slate-100">
                    {iconUrls[entry.asset] ? (
                      <img
                        src={iconUrls[entry.asset]}
                        alt={entry.name}
                        className="h-5 w-5 object-contain"
                      />
                    ) : (
                      <Server className="h-3.5 w-3.5 text-[#232F3E]" />
                    )}
                  </div>
                  <div className="min-w-0">
                    <div className="truncate text-xs font-medium text-slate-800">{entry.name}</div>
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
                  <Layers className="h-3 w-3" /> Containers ({page.topology.containers.length})
                </div>
                <div className="space-y-0.5">
                  {page.topology.containers.map((c) => (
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
                  <Box className="h-3 w-3" /> Services ({page.topology.nodes.length})
                </div>
                <div className="space-y-0.5">
                  {page.topology.nodes.map((n) => (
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
    </aside>
  );
};
