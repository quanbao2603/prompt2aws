import React from "react";

import type { ArchitectureDocument, DriftCompareResponse } from "../../../api/types";
import { IcoCompare } from "../../SvgIcon";
import { OptSel, PageScopeSelect } from "../../workbench/WorkbenchShared";

export interface DriftTopbarProps {
  policy: string;
  onPolicyChange: (next: string) => void;
  pages?: ReadonlyArray<{ id: string; name: string }>;
  selectedPageId?: string;
  onPageScopeChange?: (next: string) => void;
  primaryDisabled: boolean;
  primaryLabel: string;
  primaryTestId: string;
  onPrimaryCompare: () => void;
}

export const DriftTopbar: React.FC<DriftTopbarProps> = ({
  policy,
  onPolicyChange,
  pages,
  selectedPageId,
  onPageScopeChange,
  primaryDisabled,
  primaryLabel,
  primaryTestId,
  onPrimaryCompare
}) => (
  <div className="p2a-topbar">
    <div>
      <h2 className="text-sm font-bold">Drift Detection &amp; Controlled Bi-Directional Sync</h2>
      <p className="p2a-sm p2a-muted">Non-destructive · Stale protected · Approval-gated</p>
    </div>
    <div className="flex flex-wrap items-center gap-2">
      {pages ? (
        <PageScopeSelect
          ariaLabel="Drift Page Scope"
          testId="drift-page-select"
          pages={pages}
          value={selectedPageId ?? ""}
          onChange={(next) => onPageScopeChange?.(next)}
        />
      ) : null}
      <OptSel
        ariaLabel="Source of Truth Policy"
        value={policy}
        onChange={onPolicyChange}
        options={[
          ["manual_approval_merge", "Manual Approval"],
          ["diagram_first", "Diagram First"],
          ["terraform_first", "Terraform First"],
          ["cloud_account_first", "AWS First"]
        ]}
      />
      <button
        type="button"
        data-testid={primaryTestId}
        disabled={primaryDisabled}
        onClick={onPrimaryCompare}
        className="inline-flex h-7 items-center gap-1.5 rounded p2a-bg-aws px-3.5 text-xs font-semibold disabled:opacity-40"
      >
        <IcoCompare className="h-3.5 w-3.5" /> {primaryLabel}
      </button>
    </div>
  </div>
);

export interface DriftResultTabsProps {
  previewMode: "drift" | "iac_to_diagram" | "diagram_to_iac";
  onSelectMode: (mode: "drift" | "iac_to_diagram" | "diagram_to_iac") => void;
  hasResult: boolean;
}

const MODES = ["drift", "iac_to_diagram", "diagram_to_iac"] as const;

export const DriftResultTabs: React.FC<DriftResultTabsProps> = ({
  previewMode,
  onSelectMode,
  hasResult
}) => (
  <div className="flex items-center justify-between border-b p2a-bdr px-3 py-1.5">
    <div className="flex gap-1">
      {MODES.map((tab) => (
        <button
          key={tab}
          type="button"
          onClick={() => onSelectMode(tab)}
          className={`rounded px-2 py-1 p2a-sm font-medium ${previewMode === tab ? "p2a-navy" : "p2a-sub"}`}
        >
          {tab === "drift"
            ? "Drift Report"
            : tab === "iac_to_diagram"
              ? "IaC -> Diagram Proposal"
              : "Diagram -> IaC Proposal"}
        </button>
      ))}
    </div>
    {hasResult ? (
      <span className="p2a-btn-accent rounded border px-2 py-0.5 font-semibold p2a-xs">requires_approval=true</span>
    ) : null}
  </div>
);

export function computeTopbarCtaState(
  leftTab: "paste" | "workspace" | "cloud",
  loading: boolean,
  hasContent: boolean,
  selectedPath: string
): { disabled: boolean; label: string; testId: string } {
  const disabled =
    loading || (leftTab === "workspace" && !selectedPath) || (leftTab === "paste" && !hasContent);
  const label = loading
    ? leftTab === "cloud"
      ? "Comparing Cloud..."
      : "Comparing..."
    : leftTab === "workspace"
      ? "Compare File"
      : leftTab === "cloud"
        ? "Compare Live Cloud"
        : "Compare Sources";
  const testId =
    leftTab === "workspace"
      ? "drift-compare-path-btn"
      : leftTab === "cloud"
        ? "drift-compare-cloud-btn"
        : "drift-compare-content-btn";
  return { disabled, label, testId };
}

export type { ArchitectureDocument, DriftCompareResponse };
