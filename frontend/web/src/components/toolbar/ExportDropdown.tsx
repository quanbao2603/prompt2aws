import React, { useState } from "react";

import type { ExportBundleFormat, ExportFormat, ExportThemePreset } from "../../api/types";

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
  onCopyExport?: (format: "svg" | "png" | "mermaid", themeOverride?: ExportThemePreset) => void;
}

const THEME_PILLS: ReadonlyArray<{ id: ExportThemeSelection; label: string }> = [
  { id: "match_canvas", label: "Canvas" },
  { id: "aws_official", label: "AWS Light" },
  { id: "dark", label: "Dark" },
  { id: "minimal_bw", label: "Print B&W" }
];

interface ExportItem {
  label: string;
  format: ExportFormat;
  scale?: number;
  filenameExt?: string;
}

const CURRENT_PAGE_ITEMS: ReadonlyArray<ExportItem> = [
  { label: "Download SVG", format: "svg" },
  { label: "Download PNG (1x)", format: "png", scale: 1.0 },
  { label: "Download PNG (2x HD)", format: "png", scale: 2.0 },
  { label: "Download Draw.io (.drawio)", format: "drawio" },
  { label: "Download Draw.io XML (.drawio.xml)", format: "drawio", filenameExt: "drawio.xml" },
  { label: "Download Mermaid (.mmd)", format: "mermaid" }
];

const PROJECT_ITEMS: ReadonlyArray<ExportItem> = [
  { label: "Canonical YAML (.p2a.yaml)", format: "yaml" },
  { label: "Canonical JSON (.p2a.json)", format: "json" },
  { label: "Draw.io (All Pages)", format: "drawio_multipage" },
  { label: "Draw.io XML (All Pages)", format: "drawio_multipage", filenameExt: "drawio.xml" }
];

const BUNDLE_ITEMS: ReadonlyArray<{
  label: string;
  format: ExportBundleFormat;
  scale?: number;
}> = [
  { label: "SVG Bundle (ZIP)", format: "svg_zip" },
  { label: "PNG Bundle (ZIP)", format: "png_zip", scale: 2.0 }
];

export const ExportDropdown: React.FC<ExportDropdownProps> = ({
  pageCount,
  selectedTheme,
  onSelectTheme,
  onClose,
  onExport,
  onExportBundle,
  onCopyExport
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
      className="p2a-panel p2a-sh absolute right-0 z-50 mt-1 w-60 rounded-lg border py-1"
    >
      <div data-testid="export-theme-selector" className="border-b p2a-bdr px-2.5 pt-1 pb-2">
        <div className="p2a-sec-hdr pb-1">Theme (SVG / PNG)</div>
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
      {CURRENT_PAGE_ITEMS.map((item) => {
        const supportsTheme = item.format === "svg" || item.format === "png";
        return (
          <button
            key={item.label}
            type="button"
            onClick={() => {
              onClose();
              if (supportsTheme && themeOverride) {
                onExport(item.format, item.scale, item.filenameExt, themeOverride);
              } else if (item.filenameExt) {
                onExport(item.format, item.scale, item.filenameExt);
              } else {
                onExport(item.format, item.scale);
              }
            }}
            className="p2a-mitem"
          >
            {item.label}
          </button>
        );
      })}

      {onCopyExport ? (
        <>
          <div className="my-1 border-t p2a-bdr" />
          <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">Copy to Clipboard</div>
          {(
            [
              ["Copy SVG", "svg"],
              ["Copy PNG (2x)", "png"],
              ["Copy Mermaid", "mermaid"]
            ] as const
          ).map(([lbl, fmt]) => (
            <button
              key={fmt}
              type="button"
              data-testid={`export-copy-${fmt}`}
              onClick={() => {
                onClose();
                onCopyExport(fmt, fmt === "mermaid" ? undefined : themeOverride);
              }}
              className="p2a-mitem"
            >
              {lbl}
            </button>
          ))}
        </>
      ) : null}

      <div className="my-1 border-t p2a-bdr" />
      <div className="p2a-sec-hdr px-3 pt-1 pb-0.5">
        Project &amp; All Pages
      </div>
      {PROJECT_ITEMS.map((item) => (
        <button
          key={item.label}
          type="button"
          onClick={() => {
            onClose();
            if (item.filenameExt) onExport(item.format, item.scale, item.filenameExt);
            else onExport(item.format);
          }}
          className="p2a-mitem"
        >
          {item.label}
        </button>
      ))}

      {pageCount > 1 && onExportBundle
        ? BUNDLE_ITEMS.map((item) => (
            <button
              key={item.label}
              type="button"
              onClick={() => {
                onClose();
                if (themeOverride) onExportBundle(item.format, item.scale, themeOverride);
                else onExportBundle(item.format, item.scale);
              }}
              className="p2a-mitem"
            >
              {item.label}
            </button>
          ))
        : null}
    </div>
  );
};
