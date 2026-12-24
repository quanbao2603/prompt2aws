import React from "react";

import type { IacAiEnhanceResponse, IacTargetFormat } from "../../../api/types";
import {
  IcoCheck,
  IcoCode,
  IcoCopy,
  IcoDownload,
  IcoLayers,
  IcoShield,
  IcoSliders,
  IcoSparkles
} from "../../SvgIcon";
import type { TerraformAiViewMode } from "./TerraformAiEnhancePanel";

export type TerraformSubTab = "code" | "resources" | "settings";

export interface TerraformHeaderBarProps {
  heading: string;
  mappedCount: number;
  unmappedCount: number;
  effectiveRegion: string;
  customized: boolean;
  format: IacTargetFormat;
  onSelectFormat: (fmt: IacTargetFormat) => void;
  loading: boolean;
  aiOpen: boolean;
  onToggleAiOpen: () => void;
  showValidateHcl: boolean;
  validating: boolean;
  onValidateHcl: () => void;
  copied: boolean;
  onCopy: () => void;
  activeFile: string;
  onDownloadActiveFile: () => void;
  zipping: boolean;
  onDownloadZip: () => void;
  subTab: TerraformSubTab;
  onSelectSubTab: (tab: TerraformSubTab) => void;
  isMultiPage: boolean;
  pageScope: "active" | "all";
  onSelectPageScope: (scope: "active" | "all") => void;
  enhancement: IacAiEnhanceResponse | null;
  viewMode: TerraformAiViewMode;
}

const IAC_FORMATS: ReadonlyArray<{ id: IacTargetFormat; label: string }> = [
  { id: "terraform", label: "Terraform HCL" },
  { id: "cloudformation", label: "CloudFormation" },
  { id: "cdk", label: "AWS CDK (TS)" }
];

export const TerraformHeaderBar: React.FC<TerraformHeaderBarProps> = ({
  heading,
  mappedCount,
  unmappedCount,
  effectiveRegion,
  customized,
  format,
  onSelectFormat,
  loading,
  aiOpen,
  onToggleAiOpen,
  showValidateHcl,
  validating,
  onValidateHcl,
  copied,
  onCopy,
  activeFile,
  onDownloadActiveFile,
  zipping,
  onDownloadZip,
  subTab,
  onSelectSubTab,
  isMultiPage,
  pageScope,
  onSelectPageScope,
  enhancement,
  viewMode
}) => {
  const tabClass = (active: boolean) =>
    `flex items-center gap-1.5 px-3 py-1.5 p2a-sm font-semibold ${
      active ? "border-b-2 border-[#ff9900] p2a-txt" : "p2a-sub"
    }`;

  return (
    <>
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <div>
          <h2 className="flex items-center gap-2 text-sm font-bold p2a-txt">
            <IcoCode className="h-4 w-4 p2a-aws" />
            {heading}
          </h2>
          <p className="text-xs p2a-muted">
            Mapped: {mappedCount} · Unmapped: {unmappedCount} · {effectiveRegion}
            {customized ? " · Customized" : ""}
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <div
            role="group"
            aria-label="IaC Target Format"
            className="inline-flex rounded-lg border p2a-bdr p2a-bg-s p-0.5"
          >
            {IAC_FORMATS.map((opt) => (
              <button
                key={opt.id}
                type="button"
                disabled={loading}
                aria-pressed={format === opt.id}
                data-testid={`iac-format-${opt.id}`}
                onClick={() => onSelectFormat(opt.id)}
                className={`p2a-tr rounded-md px-2 py-1 p2a-sm font-semibold ${
                  format === opt.id ? "p2a-navy" : "p2a-sub p2a-hov"
                } disabled:opacity-40`}
              >
                {opt.label}
              </button>
            ))}
          </div>

          <button
            type="button"
            data-testid="terraform-ai-enhance-btn"
            aria-expanded={aiOpen}
            onClick={onToggleAiOpen}
            className="p2a-btn-accent inline-flex items-center gap-1 rounded-md border px-2.5 py-1 p2a-sm font-semibold"
          >
            <IcoSparkles className="h-3.5 w-3.5" /> AI Enhance
          </button>

          {showValidateHcl ? (
            <button
              type="button"
              data-testid="terraform-validate-hcl-btn"
              disabled={validating || loading}
              onClick={onValidateHcl}
              className="p2a-btn-card"
            >
              <IcoShield className="h-3.5 w-3.5" />{" "}
              {validating ? "Validating..." : "Validate HCL"}
            </button>
          ) : null}

          <button type="button" onClick={onCopy} className="p2a-btn-card">
            {copied ? (
              <IcoCheck className="h-3.5 w-3.5 p2a-tok" />
            ) : (
              <IcoCopy className="h-3.5 w-3.5" />
            )}
            {copied ? "Copied" : "Copy"}
          </button>
          <button type="button" onClick={onDownloadActiveFile} className="p2a-btn-navy">
            <IcoDownload className="h-3.5 w-3.5" /> Download {activeFile}
          </button>
          <button
            type="button"
            data-testid="terraform-download-zip-btn"
            disabled={zipping || loading}
            onClick={onDownloadZip}
            className="p2a-btn-card"
          >
            <IcoDownload className="h-3.5 w-3.5" />{" "}
            {zipping ? "Zipping..." : "Download All Files (ZIP)"}
          </button>
        </div>
      </div>

      <div className="mb-2 flex flex-wrap items-center justify-between gap-2 border-b p2a-bdr">
        <div className="flex gap-1" role="tablist" aria-label="Terraform workspace sections">
          <button
            type="button"
            role="tab"
            data-testid="terraform-subtab-code"
            aria-selected={subTab === "code"}
            onClick={() => onSelectSubTab("code")}
            className={tabClass(subTab === "code")}
          >
            <IcoCode className="h-3.5 w-3.5" /> Code
          </button>
          <button
            type="button"
            role="tab"
            data-testid="terraform-subtab-resources"
            aria-selected={subTab === "resources"}
            onClick={() => onSelectSubTab("resources")}
            className={tabClass(subTab === "resources")}
          >
            <IcoLayers className="h-3.5 w-3.5" /> Resources ({mappedCount})
          </button>
          <button
            type="button"
            role="tab"
            data-testid="terraform-subtab-settings"
            aria-selected={subTab === "settings"}
            onClick={() => onSelectSubTab("settings")}
            className={tabClass(subTab === "settings")}
          >
            <IcoSliders className="h-3.5 w-3.5" /> Settings
            {customized ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {isMultiPage ? (
            <div
              role="group"
              aria-label="IaC Page Scope"
              className="inline-flex rounded border p2a-bdr p2a-bg-s p-0.5 p2a-xs"
            >
              <button
                type="button"
                data-testid="iac-scope-active"
                aria-pressed={pageScope === "active"}
                disabled={loading}
                onClick={() => onSelectPageScope("active")}
                className={`rounded px-2 py-0.5 font-semibold ${
                  pageScope === "active" ? "p2a-navy" : "p2a-sub"
                }`}
              >
                Active Page
              </button>
              <button
                type="button"
                data-testid="iac-scope-all"
                aria-pressed={pageScope === "all"}
                disabled={loading}
                onClick={() => onSelectPageScope("all")}
                className={`rounded px-2 py-0.5 font-semibold ${
                  pageScope === "all" ? "p2a-navy" : "p2a-sub"
                }`}
              >
                All Pages (Modules)
              </button>
            </div>
          ) : null}
          {subTab === "code" && enhancement && viewMode !== "baseline" ? (
            <span className="p2a-badge-success rounded border px-2 py-0.5 p2a-xs font-semibold">
              Viewing: AI Enhanced ({enhancement.provider_id})
            </span>
          ) : null}
        </div>
      </div>
    </>
  );
};
