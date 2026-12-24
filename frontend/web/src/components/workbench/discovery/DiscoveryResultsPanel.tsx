import React, { useMemo } from "react";

import type { ArchitectureDocument, DiscoveryPreviewResponse } from "../../../api/types";
import { IdeCodeView } from "../../code/IdeCodeView";
import { IcoAlert, IcoCheck } from "../../SvgIcon";

export type DiscoveryStatusFilter = "all" | "added" | "matched" | "stale";

const countVal = (v: unknown): number => (Array.isArray(v) ? v.length : typeof v === "number" ? v : 0);
const idList = (v: unknown): string[] =>
  Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];

export function formatDiscoveryFailure(item: { service?: string; message?: string } | string): string {
  return typeof item === "string"
    ? item
    : [item.service, item.message].filter(Boolean).join(": ") || "Failure";
}

export interface DiscoveryResultsPanelProps {
  preview: DiscoveryPreviewResponse;
  target: string;
  region: string;
  mergeActive: boolean;
  customTitle: string;
  onCustomTitleChange: (next: string) => void;
  activeDocument?: ArchitectureDocument | null;
  onPreviewOnCanvas?: (preview: DiscoveryPreviewResponse) => void;
  onApprove: () => void | Promise<void>;
  busy: boolean;
  resultTab: "resources" | "capabilities";
  onResultTabChange: (tab: "resources" | "capabilities") => void;
  resFilter: string;
  onResFilterChange: (next: string) => void;
  statusFilter: DiscoveryStatusFilter;
  onStatusFilterChange: (next: DiscoveryStatusFilter) => void;
}

export const DiscoveryResultsPanel: React.FC<DiscoveryResultsPanelProps> = ({
  preview,
  target,
  region,
  mergeActive,
  customTitle,
  onCustomTitleChange,
  activeDocument,
  onPreviewOnCanvas,
  onApprove,
  busy,
  resultTab,
  onResultTabChange,
  resFilter,
  onResFilterChange,
  statusFilter,
  onStatusFilterChange
}) => {
  const prov = preview.provenance;
  const scanId = preview.scan_id ?? prov?.scan_id ?? "—";
  const truncatedAtLimit = Boolean(preview.truncated_at_limit ?? prov?.truncated_at_limit);
  const capsMap = preview.capabilities_snapshot ?? prov?.capabilities_snapshot ?? {};
  const capCount = Object.keys(capsMap).length;
  const capsDiscoverable = useMemo(
    () => Object.entries(capsMap).filter(([, c]) => c.can_discover).map(([k]) => k).sort(),
    [capsMap]
  );
  const capsRenderOnly = useMemo(
    () => Object.entries(capsMap).filter(([, c]) => !c.can_discover && c.can_render).map(([k]) => k).sort(),
    [capsMap]
  );

  const previewPage =
    (preview.layout_preview?.page_id
      ? preview.proposed_document.pages.find((p) => p.id === preview.layout_preview?.page_id)
      : undefined) ?? preview.proposed_document.pages[0];
  const containers = previewPage?.topology?.containers ?? [];
  const nodes = previewPage?.topology?.nodes ?? [];
  const edges = previewPage?.topology?.edges ?? [];
  const ms = preview.merge_summary;
  const addedNodeList = idList(ms?.added_nodes);
  const matchedNodeList = idList(ms?.matched_existing_nodes);
  const staleList = idList(ms?.stale_candidates);
  const addedNodesCount = countVal(ms?.added_nodes);
  const matchedCount = matchedNodeList.length || countVal(ms?.updated_nodes);
  const addedContainersCount = countVal(ms?.added_containers);
  const preservedPins = countVal(ms?.preserved_pinned_overrides ?? ms?.preserved_pins);
  const addedNodeSet = useMemo(() => new Set(addedNodeList), [addedNodeList]);
  const matchedNodeSet = useMemo(() => new Set(matchedNodeList), [matchedNodeList]);
  const staleSet = useMemo(() => new Set(staleList), [staleList]);

  const issues = preview.validation?.issues ?? [];
  const valErrors = issues.filter((i) => String(i.severity ?? "").toLowerCase() === "error").length;
  const valWarns = issues.length - valErrors;

  const labelLookup = useMemo(() => {
    const map = new Map<string, string>();
    for (const n of nodes) map.set(n.id, n.label || n.id);
    for (const p of activeDocument?.pages ?? []) {
      for (const n of p.topology?.nodes ?? []) {
        if (!map.has(n.id)) map.set(n.id, n.label || n.id);
      }
    }
    return map;
  }, [nodes, activeDocument]);

  const inventoryRows = useMemo(() => {
    const cMap = new Map(containers.map((c) => [c.id, c.label || c.id]));
    const rows: Array<{
      id: string;
      kind: "Container" | "Service";
      label: string;
      type: string;
      parent: string;
      ref: string;
      status: "Scope" | "Added" | "Matched" | "Discovered" | "Stale";
    }> = [
      ...containers.map((c) => ({
        id: c.id,
        kind: "Container" as const,
        label: c.label || c.id,
        type: String((c as { kind?: string }).kind ?? "container"),
        parent: cMap.get(c.parent ?? "") ?? "—",
        ref: c.id,
        status: "Scope" as const
      })),
      ...nodes.map((n) => ({
        id: n.id,
        kind: "Service" as const,
        label: n.label || n.id,
        type: n.catalog_ref?.slug ?? String(n.kind ?? "service"),
        parent: cMap.get(n.parent ?? "") ?? "—",
        ref: n.aws_ref?.arn ?? n.aws_ref?.resource_id ?? "—",
        status: addedNodeSet.has(n.id)
          ? ("Added" as const)
          : matchedNodeSet.has(n.id)
            ? ("Matched" as const)
            : staleSet.has(n.id)
              ? ("Stale" as const)
              : ("Discovered" as const)
      }))
    ];
    const q = resFilter.trim().toLowerCase();
    return rows.filter((r) => {
      if (statusFilter === "added" && r.status !== "Added") return false;
      if (statusFilter === "matched" && r.status !== "Matched") return false;
      if (statusFilter === "stale" && r.status !== "Stale") return false;
      if (!q) return true;
      return `${r.label} ${r.id} ${r.type} ${r.parent} ${r.ref} ${r.status}`.toLowerCase().includes(q);
    });
  }, [containers, nodes, resFilter, statusFilter, addedNodeSet, matchedNodeSet, staleSet]);

  const kpiCards = [
    ["Discovered Services", String(nodes.length), `+${addedNodesCount} added · ${matchedCount} matched`, "p2a-txt"],
    ["Containers (VPC / Subnet)", String(containers.length), `+${addedContainersCount} added scopes`, "p2a-txt"],
    ["Connections (Edges)", String(edges.length), "Inferred topology links", "p2a-txt"],
    [
      "Validation & Safety",
      `${valErrors} err · ${valWarns} warn`,
      `Pinned preserved: ${preservedPins} · stale: ${staleList.length}`,
      valErrors > 0 ? "p2a-tdanger" : "p2a-tok"
    ]
  ] as const;

  const tabs: ReadonlyArray<readonly ["resources" | "capabilities", string]> = [
    ["resources", `Resources (${containers.length + nodes.length})`],
    ["capabilities", "Capabilities & JSON"]
  ];
  const statusFilters: ReadonlyArray<readonly [DiscoveryStatusFilter, string]> = [
    ["all", "All"],
    ["added", `Added (${addedNodeList.length})`],
    ["matched", `Matched (${matchedNodeList.length})`],
    ["stale", `Stale (${staleList.length})`]
  ];
  const tableHeaders = ["Resource", "Scope", "Type / Service", "Parent Scope", "AWS Ref (ID / ARN)", "Status"] as const;

  return (
    <div className="p2a-s3" data-testid="discovery-preview-panel">
      <div className="p2a-card rounded-xl border p-4 text-xs">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h3 className="text-sm font-bold p2a-txt">Preview: {preview.proposed_document.meta.title}</h3>
            <p data-testid="discovery-provenance" className="mt-0.5 font-mono p2a-xs p2a-muted">
              scan_id: <strong data-testid="discovery-scan-id">{scanId}</strong> · {prov?.target_kind ?? target} · {prov?.region ?? region} · requires_approval: <strong>{String(preview.requires_approval)}</strong> · caps: {capCount} · truncated: <strong>{String(truncatedAtLimit)}</strong>
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {!mergeActive ? (
              <label className="inline-flex items-center gap-1.5 p2a-xs font-semibold p2a-sub">
                Project Name
                <input
                  type="text"
                  aria-label="Discovered Project Name"
                  data-testid="discovery-project-title-input"
                  value={customTitle}
                  onChange={(e) => onCustomTitleChange(e.target.value)}
                  placeholder={preview.proposed_document.meta.title}
                  className="p2a-input w-48 rounded border px-2 py-1 text-xs"
                />
              </label>
            ) : null}
            {onPreviewOnCanvas ? (
              <button
                type="button"
                data-testid="discovery-preview-canvas-btn"
                disabled={busy}
                onClick={() => onPreviewOnCanvas(preview)}
                className="p2a-btn-card px-3 py-1.5"
              >
                Preview on Canvas
              </button>
            ) : null}
            <button
              type="button"
              data-testid="discovery-approve-btn"
              disabled={busy || preview.requires_approval !== true}
              onClick={() => void onApprove()}
              className="p2a-btn-emerald inline-flex items-center gap-1.5 px-4 py-1.5"
            >
              <IcoCheck className="h-3.5 w-3.5" /> Approve &amp; Save
            </button>
          </div>
        </div>

        <div className="mt-3 grid grid-cols-2 gap-3 xl:grid-cols-4">
          {kpiCards.map(([lbl, val, sub, cls]) => (
            <div key={lbl} className="rounded-lg border p2a-bdr p-3">
              <div className="p2a-xs p2a-muted">{lbl}</div>
              <div className={`mt-0.5 font-mono text-xl font-bold ${cls}`}>{val}</div>
              <div className="font-mono p2a-xs p2a-muted">{sub}</div>
            </div>
          ))}
        </div>

        {truncatedAtLimit || preview.partial_failures.length > 0 || preview.unknown_resource_ids.length > 0 ? (
          <div className="mt-3 flex flex-col gap-2">
            {truncatedAtLimit ? (
              <div data-testid="discovery-truncated-badge" className="p2a-btn-accent flex items-center gap-1.5 rounded border px-2.5 py-1.5 p2a-sm">
                <IcoAlert className="h-3.5 w-3.5 p2a-twarn" /> Scan truncated (`truncated_at_limit: true`).
              </div>
            ) : null}
            {preview.partial_failures.length ? (
              <div data-testid="discovery-partial-failures" className="p2a-badge-danger rounded border p-2.5 p2a-sm">
                <strong>Partial failures ({preview.partial_failures.length})</strong>
                <ul className="mt-1 list-disc pl-4">
                  {preview.partial_failures.map((item, idx) => (
                    <li key={idx}>{formatDiscoveryFailure(item)}</li>
                  ))}
                </ul>
              </div>
            ) : null}
            {preview.unknown_resource_ids.length ? (
              <div data-testid="discovery-unknown-resources" className="p2a-btn-accent rounded border px-2.5 py-1.5 p2a-sm">
                <strong>Unknown ({preview.unknown_resource_ids.length}):</strong>{" "}
                <span className="font-mono">{preview.unknown_resource_ids.join(", ")}</span>
              </div>
            ) : null}
          </div>
        ) : null}
      </div>

      <div className="p2a-card rounded-xl border p-4 text-xs">
        <div className="flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr pb-2.5">
          <div className="inline-flex rounded-md border p2a-bdr p2a-bg-s p-0.5" role="tablist" aria-label="Discovery results view">
            {tabs.map(([id, lbl]) => (
              <button
                key={id}
                type="button"
                role="tab"
                aria-selected={resultTab === id}
                data-testid={`discovery-tab-${id}`}
                onClick={() => onResultTabChange(id)}
                className={`rounded px-2.5 py-1 font-semibold ${resultTab === id ? "p2a-navy" : "p2a-sub"}`}
              >
                {lbl}
              </button>
            ))}
          </div>
          {resultTab === "resources" ? (
            <div className="flex flex-wrap items-center gap-1.5">
              <div className="inline-flex rounded-md border p2a-bdr p-0.5" role="group" aria-label="Filter discovered resources by status">
                {statusFilters.map(([sf, lbl]) => (
                  <button
                    key={sf}
                    type="button"
                    data-testid={`discovery-status-filter-${sf}`}
                    aria-pressed={statusFilter === sf}
                    onClick={() => onStatusFilterChange(sf)}
                    className={`rounded px-2 py-0.5 p2a-xs font-semibold ${statusFilter === sf ? "p2a-btn-amber" : "p2a-sub"}`}
                  >
                    {lbl}
                  </button>
                ))}
              </div>
              <input
                type="text"
                aria-label="Filter discovered resources"
                data-testid="discovery-resource-filter"
                value={resFilter}
                onChange={(e) => onResFilterChange(e.target.value)}
                placeholder="Filter by name, service, parent, or ARN..."
                className="p2a-input w-52 rounded border px-2 py-1 text-xs"
              />
            </div>
          ) : null}
        </div>

        {resultTab === "resources" ? (
          <div className="mt-3 flex flex-col gap-3">
            <div className="max-h-[380px] overflow-auto rounded-lg border p2a-bdr">
              <table data-testid="discovery-resources-table" className="w-full text-left p2a-xs">
                <thead className="sticky top-0 z-10 border-b p2a-bdr p2a-bg-s p2a-sub">
                  <tr>
                    {tableHeaders.map((h, idx) => (
                      <th key={h} className={idx === 0 ? "py-2 pr-2 pl-3" : idx === 5 ? "py-2 pr-3 pl-2" : "px-2"}>
                        {h}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {inventoryRows.length > 0 ? (
                    inventoryRows.map((r) => (
                      <tr key={`${r.kind}-${r.id}`} className="border-t p2a-bdr-s p2a-hov">
                        <td className="py-1.5 pr-2 pl-3">
                          <div className="font-semibold p2a-txt">{r.label}</div>
                          <div className="font-mono p2a-xs p2a-muted">{r.id}</div>
                        </td>
                        <td className="px-2">
                          <span
                            className={`rounded border px-1.5 py-0.5 p2a-xs font-semibold ${
                              r.kind === "Container" ? "p2a-btn-accent" : "p2a-badge-success"
                            }`}
                          >
                            {r.kind}
                          </span>
                        </td>
                        <td className="px-2 font-mono p2a-sub">{r.type}</td>
                        <td className="px-2 p2a-muted">{r.parent}</td>
                        <td className="max-w-[240px] truncate px-2 font-mono p2a-muted" title={r.ref}>
                          {r.ref}
                        </td>
                        <td className="py-1.5 pr-3 pl-2">
                          <span className="rounded border p2a-bdr px-1.5 py-0.5 font-mono p2a-xs">{r.status}</span>
                        </td>
                      </tr>
                    ))
                  ) : (
                    <tr>
                      <td colSpan={6} className="px-3 py-6 text-center p2a-muted">
                        No resources matched this filter.
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            </div>

            {staleList.length > 0 ? (
              <div
                data-testid="discovery-stale-candidates"
                className="rounded-lg border border-amber-500/35 bg-amber-500/10 px-3 py-2 p2a-xs p2a-twarn"
              >
                <strong>Stale candidates ({staleList.length}, preserved — never auto-deleted):</strong>{" "}
                <span className="font-mono">
                  {staleList.map((id) => (labelLookup.get(id) ? `${labelLookup.get(id)} (${id})` : id)).join(", ")}
                </span>
              </div>
            ) : null}

            {issues.length > 0 ? (
              <div className="rounded-lg border p2a-bdr p-2.5">
                <div className="mb-1 font-semibold p2a-txt">Validation issues ({issues.length})</div>
                <ul className="list-disc space-y-0.5 pl-4 p2a-xs p2a-muted">
                  {issues.slice(0, 12).map((iss, idx) => (
                    <li key={idx}>
                      <span className="font-mono font-semibold">{String(iss.severity ?? "info")}:</span>{" "}
                      {String(iss.message ?? iss.code ?? JSON.stringify(iss))}
                    </li>
                  ))}
                </ul>
              </div>
            ) : null}
          </div>
        ) : (
          <div className="mt-3 flex flex-col gap-3" data-testid="discovery-json-view">
            <div className="flex flex-wrap gap-2 p2a-xs">
              {capsDiscoverable.length > 0 ? (
                <span className="p2a-badge-success rounded-full border p2a-bdr px-2 py-0.5 font-mono">
                  Discoverable ({capsDiscoverable.length}): {capsDiscoverable.join(", ")}
                </span>
              ) : null}
              {capsRenderOnly.length > 0 ? (
                <span className="rounded-full border p2a-bdr px-2 py-0.5 font-mono p2a-muted">
                  Render-only ({capsRenderOnly.length}): {capsRenderOnly.join(", ")}
                </span>
              ) : null}
            </div>
            <IdeCodeView
              code={JSON.stringify(
                {
                  provenance: preview.provenance,
                  merge_summary: preview.merge_summary,
                  counts: { containers: containers.length, nodes: nodes.length, edges: edges.length },
                  validation: preview.validation
                },
                null,
                2
              )}
              language="json"
              showLineNumbers
              compact
              className="max-h-72 rounded-lg"
            />
          </div>
        )}
      </div>
    </div>
  );
};

export default DiscoveryResultsPanel;
