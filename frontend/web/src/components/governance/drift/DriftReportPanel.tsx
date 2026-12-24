import React, { useMemo, useState } from "react";

import type { ArchitectureDocument, DriftItem, DriftReport } from "../../../api/types";
import { IcoAlert, IcoEye, IcoSearch } from "../../SvgIcon";
import { OptSel } from "../../workbench/WorkbenchShared";
import { suggestionToLinkInput, type LinkTargetInput } from "./driftHelpers";

const CLS_BADGE = "rounded border px-2 py-0.5 font-semibold";

type FilterKind = "all" | "added" | "changed" | "stale";

function normalizeKind(raw: string): string {
  return raw.trim().toLowerCase().replace(/([a-z])([A-Z])/g, "$1_$2");
}

function kindLabel(raw: string): string {
  const k = normalizeKind(raw);
  if (k === "added_in_source") return "Added in Source";
  if (k === "removed_from_source") return "Stale / Missing";
  if (k === "changed_in_source") return "Changed in Source";
  if (k === "changed_in_diagram") return "Changed in Diagram";
  if (k === "conflict") return "Conflict";
  return raw;
}

export interface DriftReportPanelProps {
  report: DriftReport;
  document?: ArchitectureDocument | null;
  scopedPageId?: string;
  comparedSource?: string;
  linkingBusy?: boolean;
  onHighlight?: (nodeId: string, pageId?: string) => void;
  onLinkMatches?: (links: LinkTargetInput[]) => void;
}

export const DriftReportPanel: React.FC<DriftReportPanelProps> = ({
  report,
  document,
  scopedPageId,
  comparedSource,
  linkingBusy,
  onHighlight,
  onLinkMatches
}) => {
  const [filter, setFilter] = useState<FilterKind>("all");
  const [query, setQuery] = useState("");
  const [manualTargets, setManualTargets] = useState<Record<string, string>>({});

  const scopedPages = useMemo(() => {
    const all = document?.pages ?? [];
    return scopedPageId && all.some((p) => p.id === scopedPageId)
      ? all.filter((p) => p.id === scopedPageId)
      : all;
  }, [document, scopedPageId]);

  const elementPageMap = useMemo(() => {
    const map = new Map<string, string>();
    for (const page of scopedPages) {
      for (const c of page.topology.containers) map.set(c.id, page.id);
      for (const n of page.topology.nodes) map.set(n.id, page.id);
    }
    return map;
  }, [scopedPages]);

  const diagramIds = useMemo(() => new Set(elementPageMap.keys()), [elementPageMap]);

  const diagramNodeOptions = useMemo(() => {
    const opts: [string, string][] = [];
    const showPage = scopedPages.length > 1;
    for (const page of scopedPages) {
      const suffix = showPage ? ` [${page.name || page.id}]` : "";
      for (const n of page.topology.nodes) {
        opts.push([n.id, `${n.label} (${n.id})${suffix}`]);
      }
      for (const c of page.topology.containers) {
        if (c.id !== "aws_cloud") opts.push([c.id, `${c.label} [container] (${c.id})${suffix}`]);
      }
    }
    return opts;
  }, [scopedPages]);

  const counts = useMemo(() => {
    let added = 0;
    let changed = 0;
    let stale = 0;
    for (const it of report.items) {
      const k = normalizeKind(it.kind);
      if (k === "added_in_source") added += 1;
      else if (k === "removed_from_source") stale += 1;
      else changed += 1;
    }
    return { added, changed, stale };
  }, [report.items]);

  const visibleItems = useMemo(() => {
    const q = query.trim().toLowerCase();
    return report.items.filter((it) => {
      const k = normalizeKind(it.kind);
      if (filter === "added" && k !== "added_in_source") return false;
      if (filter === "changed" && k !== "changed_in_source" && k !== "conflict" && k !== "changed_in_diagram") return false;
      if (filter === "stale" && k !== "removed_from_source") return false;
      if (!q) return true;
      return (
        it.identity_key.toLowerCase().includes(q) ||
        it.element_id.toLowerCase().includes(q) ||
        it.resource_type.toLowerCase().includes(q)
      );
    });
  }, [report.items, filter, query]);

  const suggestions = report.suggested_matches ?? [];
  const canLink = Boolean(document && onLinkMatches);

  const handleManualLink = (item: DriftItem) => {
    const targetId = manualTargets[`${item.identity_key}-${item.kind}`];
    if (!targetId || !onLinkMatches) return;
    const ownerPageId = elementPageMap.get(targetId);
    const ownerPage = ownerPageId ? scopedPages.find((p) => p.id === ownerPageId) : scopedPages[0];
    const isContainer = Boolean(ownerPage?.topology.containers.some((c) => c.id === targetId));
    onLinkMatches([
      {
        element_id: targetId,
        is_container: isContainer,
        source_resource_type: item.resource_type,
        suggested_terraform_address: item.identity_key.startsWith("tf:")
          ? item.identity_key.slice(3)
          : undefined,
        suggested_arn: item.identity_key.startsWith("arn:")
          ? item.identity_key.slice(4)
          : undefined,
        suggested_cfn_logical_id: item.identity_key.startsWith("cfn:")
          ? item.identity_key.slice(4)
          : undefined
      }
    ]);
  };

  return (
    <div className="p2a-s2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap gap-2 p2a-sm">
          <span className={`p2a-badge-success ${CLS_BADGE}`}>In Sync: {report.in_sync_count}</span>
          <span className={`p2a-btn-accent ${CLS_BADGE}`}>Drift Items: {report.items.length}</span>
          <span className="rounded p2a-bg-ch px-2 py-0.5 font-semibold p2a-sub">
            Stale Candidates (Protected): {report.stale_candidates.length}
          </span>
        </div>
        {comparedSource ? (
          <span className="rounded p2a-bg-s px-2 py-0.5 font-mono p2a-xs p2a-sub">
            Compared: {comparedSource}
          </span>
        ) : null}
      </div>

      {suggestions.length > 0 && canLink ? (
        <div className="rounded border p2a-bdr p2a-bg-s p-2.5">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="font-semibold p2a-txt">Suggested Resource Matches ({suggestions.length})</div>
              <div className="p2a-xs p2a-muted">
                Same AWS service type detected on both diagram and source — link in 1 click to unify identity.
              </div>
            </div>
            <button
              type="button"
              data-testid="drift-link-all-btn"
              disabled={linkingBusy}
              onClick={() => onLinkMatches?.(suggestions.map(suggestionToLinkInput))}
              className="rounded p2a-btn-accent px-2.5 py-1 p2a-xs font-semibold disabled:opacity-40"
            >
              Link All ({suggestions.length})
            </button>
          </div>
          <div className="flex flex-col gap-1.5">
            {suggestions.map((m) => (
              <div
                key={`${m.diagram_element_id}-${m.source_identity_key}`}
                className="flex flex-wrap items-center justify-between gap-2 rounded border p2a-bdr p2a-bg-ch px-2 py-1.5"
              >
                <div className="min-w-0 flex-1 font-mono p2a-xs">
                  <span className="font-semibold p2a-txt">{m.diagram_element_id}</span>
                  <span className="p2a-muted"> ({m.diagram_label})</span>
                  <span className="px-1.5 p2a-tinf">↔</span>
                  <span className="font-semibold p2a-txt">{m.source_identity_key}</span>
                  <span className="ml-1.5 rounded px-1.5 py-0.5 p2a-badge-success uppercase p2a-xs">
                    {m.confidence}
                  </span>
                </div>
                <button
                  type="button"
                  data-testid={`drift-link-suggestion-${m.diagram_element_id}`}
                  disabled={linkingBusy}
                  onClick={() => onLinkMatches?.([suggestionToLinkInput(m)])}
                  className="rounded border p2a-bdr px-2 py-0.5 p2a-xs font-semibold p2a-tinf disabled:opacity-40"
                >
                  Link
                </button>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {report.items.length > 0 ? (
        <div className="flex flex-wrap items-center gap-1.5">
          {([
            ["all", `All (${report.items.length})`],
            ["added", `Added (${counts.added})`],
            ["changed", `Changed (${counts.changed})`],
            ["stale", `Stale (${counts.stale})`]
          ] as const).map(([id, label]) => (
            <button
              key={id}
              type="button"
              onClick={() => setFilter(id)}
              className={`rounded border px-2 py-0.5 p2a-xs font-medium ${
                filter === id ? "p2a-navy" : "p2a-bdr p2a-sub"
              }`}
            >
              {label}
            </button>
          ))}
          <div className="relative ml-auto min-w-36 max-w-52 flex-1">
            <IcoSearch className="pointer-events-none absolute left-2 top-1.5 h-3 w-3 p2a-muted" />
            <input
              type="text"
              aria-label="Filter drift items"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter by name or id..."
              className="w-full rounded border p2a-bdr p2a-bg-s py-1 pl-7 pr-2 p2a-xs focus:outline-none"
            />
          </div>
        </div>
      ) : null}

      {visibleItems.length === 0 && report.items.length > 0 ? (
        <p className="p2a-sm p2a-muted">No drift items match the current filter.</p>
      ) : null}

      {visibleItems.map((item) => {
        const k = normalizeKind(item.kind);
        const inDiagram = diagramIds.has(item.element_id);
        const pickKey = `${item.identity_key}-${item.kind}`;
        return (
          <div key={pickKey} className="rounded border p2a-bdr p-2.5">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="rounded bg-slate-800 px-1.5 py-0.5 font-mono p2a-xs text-white">
                {kindLabel(item.kind)}
              </span>
              <span
                className={`p2a-tag uppercase ${
                  item.severity === "high" || item.severity === "critical" ? "p2a-badge-danger" : "p2a-btn-accent"
                }`}
              >
                {item.severity}
              </span>
              <span className="font-mono p2a-sm font-semibold">{item.identity_key}</span>
              <span className="p2a-xs p2a-muted">({item.resource_type})</span>
              {item.stale_candidate ? (
                <span className="p2a-btn-accent inline-flex items-center gap-0.5 rounded border px-1.5 py-0.5 p2a-xs font-semibold">
                  <IcoAlert className="h-3 w-3" /> stale_candidate
                </span>
              ) : null}
              {inDiagram && onHighlight ? (
                <button
                  type="button"
                  data-testid={`drift-highlight-${item.element_id}`}
                  onClick={() => onHighlight(item.element_id, elementPageMap.get(item.element_id))}
                  className="ml-auto inline-flex items-center gap-1 rounded border p2a-bdr px-2 py-0.5 p2a-xs p2a-tinf hover:opacity-80"
                >
                  <IcoEye className="h-3 w-3" /> Highlight on Canvas
                </button>
              ) : null}
            </div>

            {item.field_diffs.length ? (
              <ul className="mt-1.5 flex flex-col gap-1 border-t p2a-bdr pt-1.5">
                {item.field_diffs.map((d) => (
                  <li key={d.field} className="flex flex-wrap items-center gap-1.5 font-mono p2a-xs">
                    <span className="font-semibold p2a-txt">{d.field}:</span>
                    <span className="p2a-muted">{d.diagram_value ?? "unset"}</span>
                    <span className="p2a-muted">-&gt;</span>
                    <span className="p2a-tinf">{d.source_value ?? "unset"}</span>
                  </li>
                ))}
              </ul>
            ) : null}

            <p className="mt-1 p2a-sm p2a-sub">{item.recommended_action}</p>

            {k === "added_in_source" && canLink && diagramNodeOptions.length > 0 ? (
              <div className="mt-2 flex flex-wrap items-center gap-1.5 border-t p2a-bdr pt-2">
                <span className="p2a-xs p2a-muted">Maps to diagram element:</span>
                <OptSel
                  ariaLabel={`Link ${item.element_id} to diagram node`}
                  value={manualTargets[pickKey] ?? ""}
                  onChange={(val) => setManualTargets((prev) => ({ ...prev, [pickKey]: val }))}
                  className="max-w-48 p2a-xs"
                  options={[["", "Choose element..."], ...diagramNodeOptions]}
                />
                <button
                  type="button"
                  disabled={!manualTargets[pickKey] || linkingBusy}
                  onClick={() => handleManualLink(item)}
                  className="rounded border p2a-bdr px-2 py-0.5 p2a-xs font-semibold p2a-tinf disabled:opacity-40"
                >
                  Link to Diagram Node
                </button>
              </div>
            ) : null}
          </div>
        );
      })}
    </div>
  );
};
