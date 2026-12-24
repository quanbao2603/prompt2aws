import React, { useMemo, useState } from "react";

import type { ArchitectureDocument } from "../../../api/types";
import { IcoAlert, IcoCheck, IcoCode, IcoSearch } from "../../SvgIcon";

export interface TerraformResourcesTabProps {
  mappedResources: string[];
  unmappedIds: string[];
  warnings: Array<{ code: string; element_id: string; message: string }>;
  files: Record<string, string>;
  document?: ArchitectureDocument | null;
  activePageId?: string;
  allPages?: boolean;
  onOpenFile: (fileName: string, line?: number) => void;
  onHighlightNode?: (id: string) => void;
}

function locateResourceInFiles(
  resourceAddr: string,
  files: Record<string, string>
): { file: string; line: number } | null {
  const fileNames = Object.keys(files);
  if (fileNames.length === 0) return null;
  const leaf = resourceAddr.includes(".")
    ? resourceAddr.slice(resourceAddr.lastIndexOf(".") + 1)
    : resourceAddr;
  const escapedAddr = resourceAddr.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const escapedLeaf = leaf.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const exactPattern = new RegExp(`(?:resource\\s+"[^"]+"\\s+"${escapedLeaf}"|["']${escapedLeaf}["']|${escapedAddr})`);
  for (const name of fileNames) {
    const lines = (files[name] ?? "").replace(/\r\n/g, "\n").split("\n");
    for (let idx = 0; idx < lines.length; idx += 1) {
      const l = lines[idx];
      if (l.includes(resourceAddr) || exactPattern.test(l)) {
        return { file: name, line: idx + 1 };
      }
    }
  }
  return null;
}

export const TerraformResourcesTab: React.FC<TerraformResourcesTabProps> = ({
  mappedResources,
  unmappedIds,
  warnings,
  files,
  document,
  activePageId,
  allPages = false,
  onOpenFile,
  onHighlightNode
}) => {
  const [query, setQuery] = useState("");

  const elementIndex = useMemo(() => {
    const map = new Map<string, { label: string; kind: string; slug?: string }>();
    const pages = document?.pages ?? [];
    const targetPages = allPages
      ? pages
      : [pages.find((p) => p.id === activePageId) ?? pages[0]].filter((p): p is NonNullable<typeof p> => Boolean(p));
    for (const page of targetPages) {
      for (const c of page.topology?.containers ?? []) {
        map.set(c.id, { label: c.label || c.id, kind: c.kind });
      }
      for (const n of page.topology?.nodes ?? []) {
        map.set(n.id, {
          label: n.label || n.id,
          kind: n.kind,
          slug: n.catalog_ref?.slug
        });
      }
    }
    return map;
  }, [document, activePageId, allPages]);

  const q = query.trim().toLowerCase();
  const filteredMapped = useMemo(
    () => mappedResources.filter((r) => !q || r.toLowerCase().includes(q)),
    [mappedResources, q]
  );
  const filteredUnmapped = useMemo(
    () =>
      unmappedIds.filter((id) => {
        if (!q) return true;
        const meta = elementIndex.get(id);
        return (
          id.toLowerCase().includes(q) ||
          (meta?.label.toLowerCase().includes(q) ?? false) ||
          (meta?.slug?.toLowerCase().includes(q) ?? false)
        );
      }),
    [unmappedIds, elementIndex, q]
  );
  const filteredWarnings = useMemo(
    () =>
      warnings.filter(
        (w) =>
          !q ||
          w.code.toLowerCase().includes(q) ||
          w.element_id.toLowerCase().includes(q) ||
          w.message.toLowerCase().includes(q)
      ),
    [warnings, q]
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-auto p-3" data-testid="terraform-resources-tab">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 p2a-xs">
          <span className="p2a-badge-success rounded border px-2 py-0.5 font-semibold">
            Mapped: {mappedResources.length}
          </span>
          <span className="p2a-btn-accent rounded border px-2 py-0.5 font-semibold">
            Unmapped: {unmappedIds.length}
          </span>
          <span
            className={`rounded border px-2 py-0.5 font-semibold ${
              warnings.length > 0 ? "p2a-badge-danger" : "p2a-chip"
            }`}
          >
            Warnings: {warnings.length}
          </span>
        </div>
        <div className="relative min-w-[180px] flex-1 sm:max-w-xs">
          <IcoSearch className="pointer-events-none absolute top-1/2 left-2 h-3.5 w-3.5 -translate-y-1/2 p2a-muted" />
          <input
            type="text"
            aria-label="Filter Terraform resources"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter resources, IDs, warnings..."
            className="p2a-input w-full rounded border py-1 pr-2 pl-7 font-mono p2a-xs"
          />
        </div>
      </div>

      {filteredUnmapped.length > 0 ? (
        <section className="rounded border p2a-bdr p2a-bg-s p-2.5">
          <h4 className="mb-2 flex items-center gap-1.5 font-semibold p2a-sm p2a-twarn">
            <IcoAlert className="h-3.5 w-3.5" /> Unmapped Diagram Elements ({filteredUnmapped.length})
          </h4>
          <p className="mb-2 p2a-xs p2a-muted">
            Non-infrastructure actors, clients, or custom nodes without an AWS IaC template are skipped instead of being fabricated.
          </p>
          <ul className="flex flex-col gap-1.5">
            {filteredUnmapped.map((id) => {
              const meta = elementIndex.get(id);
              return (
                <li
                  key={id}
                  className="flex flex-wrap items-center justify-between gap-2 rounded border p2a-bdr p2a-card px-2.5 py-1.5 p2a-xs"
                >
                  <div className="min-w-0">
                    <span className="font-semibold p2a-txt">{meta?.label ?? id}</span>
                    <span className="ml-2 font-mono p2a-muted">
                      {id}
                      {meta?.slug ? ` · ${meta.slug}` : meta?.kind ? ` · ${meta.kind}` : ""}
                    </span>
                  </div>
                  {onHighlightNode && meta ? (
                    <button
                      type="button"
                      data-testid={`terraform-resource-highlight-${id}`}
                      onClick={() => onHighlightNode(id)}
                      className="p2a-cbtn shrink-0"
                    >
                      Highlight on Canvas
                    </button>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}

      {filteredWarnings.length > 0 ? (
        <section className="rounded border p2a-bdr p2a-bg-s p-2.5">
          <h4 className="mb-2 flex items-center gap-1.5 font-semibold p2a-sm p2a-twarn">
            <IcoAlert className="h-3.5 w-3.5" /> Generator Warnings ({filteredWarnings.length})
          </h4>
          <ul className="flex flex-col gap-1.5">
            {filteredWarnings.map((w, idx) => (
              <li
                key={`${w.code}-${w.element_id}-${idx}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded border p2a-bdr p2a-card px-2.5 py-1.5 p2a-xs"
              >
                <div className="min-w-0 flex-1">
                  <span className="mr-2 rounded p2a-chip px-1.5 py-0.5 font-mono font-semibold">{w.code}</span>
                  <span className="p2a-txt">{w.message}</span>
                  {w.element_id ? (
                    <span className="ml-2 font-mono p2a-muted">({w.element_id})</span>
                  ) : null}
                </div>
                {onHighlightNode && w.element_id ? (
                  <button
                    type="button"
                    onClick={() => onHighlightNode(w.element_id)}
                    className="p2a-cbtn shrink-0"
                  >
                    Highlight on Canvas
                  </button>
                ) : null}
              </li>
            ))}
          </ul>
        </section>
      ) : null}

      <section className="rounded border p2a-bdr p2a-bg-s p-2.5">
        <h4 className="mb-2 flex items-center gap-1.5 font-semibold p2a-sm p2a-sub">
          <IcoCheck className="h-3.5 w-3.5 p2a-tok" /> Mapped Resources ({filteredMapped.length})
        </h4>
        {filteredMapped.length === 0 ? (
          <p className="p2a-xs p2a-muted">No mapped resources match your filter.</p>
        ) : (
          <ul className="grid grid-cols-1 gap-1.5 md:grid-cols-2">
            {filteredMapped.map((addr) => {
              const loc = locateResourceInFiles(addr, files);
              return (
                <li
                  key={addr}
                  className="flex items-center justify-between gap-2 rounded border p2a-bdr p2a-card px-2.5 py-1.5 p2a-xs"
                >
                  <span className="truncate font-mono p2a-txt" title={addr}>{addr}</span>
                  {loc ? (
                    <button
                      type="button"
                      data-testid={`terraform-resource-open-${addr}`}
                      onClick={() => onOpenFile(loc.file, loc.line)}
                      className="p2a-cbtn inline-flex shrink-0 items-center gap-1"
                    >
                      <IcoCode className="h-3 w-3" /> {loc.file}:{loc.line}
                    </button>
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
      </section>
    </div>
  );
};
