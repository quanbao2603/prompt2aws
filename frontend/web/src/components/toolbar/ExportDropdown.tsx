import React, { useState } from "react";

import { EXPORT_FORMAT_REGISTRY } from "../../api/exportFormatRegistry";
import type {
  CopyableExportFormat,
  ExportBundleFormat,
  ExportFormat,
  ExportThemePreset
} from "../../api/types";

export type ExportThemeSelection = "match_canvas" | ExportThemePreset;

interface ExportDropdownProps {
  pageCount: number;
  selectedTheme?: ExportThemeSelection;
  onSelectTheme?: (theme: ExportThemeSelection) => void;
  onClose: () => void;
  onExport: (
    format: ExportFormat,
    scale?: number,
    filenameExt?: string,
    themeOverride?: ExportThemePreset
  ) => void;
  onExportBundle?: (
    format: ExportBundleFormat,
    scale?: number,
    themeOverride?: ExportThemePreset
  ) => void;
  onCopyExport?: (format: CopyableExportFormat, themeOverride?: ExportThemePreset) => void;
  onOpenArchitectureSpec?: () => void;
}

const THEME_PILLS: ReadonlyArray<{ id: ExportThemeSelection; label: string }> = [
  { id: "match_canvas", label: "Canvas" },
  { id: "aws_official", label: "AWS Light" },
  { id: "dark", label: "Dark" },
  { id: "minimal_bw", label: "Print B&W" }
];

type RegistryEntry = (typeof EXPORT_FORMAT_REGISTRY)[number];
type ArtifactEntry = Extract<RegistryEntry, { downloadMode: "artifact" }>;
type BundleEntry = Extract<RegistryEntry, { downloadMode: "bundle" }>;
type CopyEntry = Extract<RegistryEntry, { supportsCopy: true }>;

const CURRENT_PAGE_ENTRIES = EXPORT_FORMAT_REGISTRY.filter(
  (e): e is ArtifactEntry => e.downloadMode === "artifact" && e.menuGroup === "current_page"
);
const PROJECT_ARTIFACT_ENTRIES = EXPORT_FORMAT_REGISTRY.filter(
  (e): e is ArtifactEntry => e.downloadMode === "artifact" && e.menuGroup === "project"
);
const PROJECT_BUNDLE_ENTRIES = EXPORT_FORMAT_REGISTRY.filter(
  (e): e is BundleEntry => e.downloadMode === "bundle" && e.menuGroup === "project"
);
const COPY_ENTRIES = EXPORT_FORMAT_REGISTRY.filter(
  (e): e is CopyEntry => "supportsCopy" in e && e.supportsCopy === true
);

export const ExportDropdown: React.FC<ExportDropdownProps> = ({
  pageCount,
  selectedTheme,
  onSelectTheme,
  onClose,
  onExport,
  onExportBundle,
  onCopyExport,
  onOpenArchitectureSpec
}) => {
  const [localTheme, setLocalTheme] = useState<ExportThemeSelection>("match_canvas");
  const activeTheme = selectedTheme ?? localTheme;
  const themeOverride: ExportThemePreset | undefined =
    activeTheme === "match_canvas" ? undefined : activeTheme;
  const pickTheme = (next: ExportThemeSelection) => {
    if (onSelectTheme) onSelectTheme(next);
    else setLocalTheme(next);
  };

  return (
    <div
      role="menu"
      aria-label="Export options"
      data-testid="export-dropdown"
      className="p2a-panel p2a-sh absolute right-0 z-50 mt-1 w-60 rounded-lg border py-1"
    >
      <div data-testid="export-theme-selector" className="border-b p2a-bdr px-2.5 pt-1 pb-2">
        <div className="p2a-sec-hdr pb-1">Theme (SVG / PNG / PDF)</div>
        <div role="radiogroup" aria-label="Export theme preset" className="grid grid-cols-2 gap-1">
          {THEME_PILLS.map((pill) => {
            const active = activeTheme === pill.id;
            return (
              <button
                key={pill.id}
                type="button"
                role="radio"
                aria-checked={active}
                data-testid={`export-theme-pill-${pill.id}`}
                onClick={(ev) => {
                  ev.stopPropagation();
                  pickTheme(pill.id);
                }}
                className={`rounded border px-2 py-0.5 text-center p2a-xs font-medium p2a-tr ${
                  active ? "p2a-b-aws p2a-acc p2a-txt font-semibold" : "p2a-card p2a-sub p2a-hov"
                }`}
              >
                {pill.label}
              </button>
            );
          })}
        </div>
      </div>

      <div className="p2a-sec-hdr px-3 pt-1.5 pb-0.5">
        Current Page
      </div>
      {CURRENT_PAGE_ENTRIES.flatMap((entry) =>
        entry.menuVariants.map((variant) => {
          const scale = "scale" in variant ? variant.scale : undefined;
          const filenameExt = "filenameExt" in variant ? variant.filenameExt : undefined;
          return (
            <button
              key={variant.label}
              type="button"
              onClick={() => {
                onClose();
                if (entry.supportsTheme && themeOverride) {
                  onExport(entry.id, scale, filenameExt, themeOverride);
                } else if (filenameExt) {
                  onExport(entry.id, scale, filenameExt);
                } else {
                  onExport(entry.id, scale);
                }
              }}
              className="p2a-mitem"
            >
              {variant.label}
            </button>
          );
        })
      )}

      {onCopyExport ? (
        <>
          <div className="my-1 border-t p2a-bdr" />
          <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Copy to Clipboard</div>
          {COPY_ENTRIES.map((entry) => (
            <button
              key={entry.id}
              type="button"
              data-testid={`export-copy-${entry.id}`}
              onClick={() => {
                onClose();
                onCopyExport(entry.id, entry.supportsTheme ? themeOverride : undefined);
              }}
              className="p2a-mitem"
            >
              {entry.copyLabel}
            </button>
          ))}
        </>
      ) : null}

      <div className="my-1 border-t p2a-bdr" />
      <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">
        Project &amp; All Pages
      </div>
      {PROJECT_ARTIFACT_ENTRIES.flatMap((entry) =>
        entry.menuVariants.map((variant) => {
          const scale = "scale" in variant ? variant.scale : undefined;
          const filenameExt = "filenameExt" in variant ? variant.filenameExt : undefined;
          return (
            <button
              key={variant.label}
              type="button"
              onClick={() => {
                onClose();
                if (entry.supportsTheme && themeOverride) {
                  onExport(entry.id, scale, filenameExt, themeOverride);
                } else if (filenameExt) onExport(entry.id, scale, filenameExt);
                else if (scale !== undefined) onExport(entry.id, scale);
                else onExport(entry.id);
              }}
              className="p2a-mitem"
            >
              {variant.label}
            </button>
          );
        })
      )}

      {pageCount > 1 && onExportBundle
        ? PROJECT_BUNDLE_ENTRIES.flatMap((entry) =>
            entry.menuVariants.map((variant) => {
              const scale = "scale" in variant ? variant.scale : undefined;
              return (
                <button
                  key={variant.label}
                  type="button"
                  onClick={() => {
                    onClose();
                    if (themeOverride) onExportBundle(entry.id, scale, themeOverride);
                    else onExportBundle(entry.id, scale);
                  }}
                  className="p2a-mitem"
                >
                  {variant.label}
                </button>
              );
            })
          )
        : null}

      {onOpenArchitectureSpec ? (
        <>
          <div className="my-1 border-t p2a-bdr" />
          <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Documentation</div>
          <button
            type="button"
            data-testid="export-architecture-spec-btn"
            onClick={() => {
              onClose();
              onOpenArchitectureSpec();
            }}
            className="p2a-mitem"
          >
            Generate Architecture Spec (.md)
          </button>
        </>
      ) : null}
    </div>
  );
};
