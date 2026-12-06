import React from "react";
import { AlertTriangle } from "lucide-react";
import type { ArchitectureBlueprintDto, LayoutResult, SpecCoverageReportDto } from "../../api/types";

export interface SpecCoverageSummaryProps {
  coverage?: SpecCoverageReportDto | null;
  blueprint?: ArchitectureBlueprintDto | null;
  pageLayouts?: LayoutResult[];
  activePreviewPageId?: string;
  onSelectPreviewPage?: (pageId: string) => void;
}

const STATUS_CLS: Record<string, string> = {
  exact: "p2a-badge-success",
  partial: "p2a-btn-accent",
  missing: "p2a-badge-danger",
  ambiguous: "p2a-btn-accent",
  unsupported: "p2a-badge-danger"
};

export const SpecCoverageSummary: React.FC<SpecCoverageSummaryProps> = ({
  coverage, blueprint, pageLayouts = [], activePreviewPageId, onSelectPreviewPage
}) => {
  const pages = (pageLayouts.length > 0 ? pageLayouts : blueprint?.pages ?? []).map((p, i) => ({
    id: p.page_id,
    label: ("page_name" in p ? p.page_name : blueprint?.pages.find((b) => b.page_id === p.page_id)?.page_name) || `Page ${i + 1}`
  }));

  const needsReview = Boolean(
    coverage && (!coverage.passes_threshold || !coverage.hard_requirements_satisfied || coverage.items.some((i) => i.requires_human_review))
  );
  const unk = blueprint?.unknown_services ?? [];

  return (
    <div data-testid="spec-coverage-summary" className="mt-2 space-y-1.5 border-t border-[var(--p2a-border-subtle)] pt-2 text-[10px]">
      {pages.length > 1 && onSelectPreviewPage ? (
        <div data-testid="preview-page-switcher" className="flex flex-wrap gap-1">
          {pages.map((p, i) => {
            const active = activePreviewPageId ? activePreviewPageId === p.id : i === 0;
            return (
              <button key={p.id} type="button" data-testid={`preview-page-btn-${p.id}`} onClick={() => onSelectPreviewPage(p.id)} className={`rounded-md border px-2 py-0.5 font-semibold ${active ? "border-[#FF9900] bg-[#232F3E] text-white" : "p2a-input text-[var(--p2a-text-secondary)]"}`}>
                P{i + 1}: {p.label}
              </button>
            );
          })}
        </div>
      ) : null}

      {coverage ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-1">
            <span className="font-semibold text-[var(--p2a-text)]">Spec Coverage: {Math.round(coverage.coverage_pct)}% ({coverage.exact_count}/{coverage.total_requirements})</span>
            <span className="font-mono text-[var(--p2a-text-muted)]">E:{coverage.exact_count} P:{coverage.partial_count} M:{coverage.missing_count} A:{coverage.ambiguous_count} U:{coverage.unsupported_count}</span>
          </div>
          {needsReview ? (
            <div data-testid="coverage-review-warning" className="p2a-btn-accent flex items-center gap-1 rounded border px-2 py-1 font-medium">
              <AlertTriangle className="h-3 w-3 shrink-0" />
              <span>Human review required (&lt;{coverage.threshold_pct}% or hard REQ gap).</span>
            </div>
          ) : null}
          {coverage.items.length > 0 ? (
            <div className="max-h-36 space-y-1 overflow-y-auto">
              {coverage.items.map((it) => (
                <div key={it.requirement_id} className="rounded border border-[var(--p2a-border)] px-2 py-1">
                  <div className="flex items-center justify-between gap-1">
                    <span className="truncate font-semibold text-[var(--p2a-text)]">{it.requirement_id}: {it.title}</span>
                    <span className={`shrink-0 rounded border px-1 font-mono uppercase ${STATUS_CLS[it.status] ?? "p2a-card"}`}>{it.status}</span>
                  </div>
                  <div className="truncate text-[var(--p2a-text-muted)]">
                    {it.source_section_indices.length > 0 ? `§${it.source_section_indices.join(",")} · ` : ""}
                    {it.evidence_summary}
                    {it.missing_services.length > 0 ? ` (missing: ${it.missing_services.join(", ")})` : ""}
                  </div>
                </div>
              ))}
            </div>
          ) : null}
        </>
      ) : null}

      {unk.length > 0 ? (
        <div data-testid="coverage-unknown-services" className="p2a-badge-danger rounded border px-2 py-1">
          <strong>Unknown services ({unk.length}):</strong> {unk.join(", ")}
        </div>
      ) : null}
    </div>
  );
};

export default SpecCoverageSummary;
