import React from "react";

import type { ExportBundleFormat, ExportFormat } from "../../api/types";

interface ExportDropdownProps {
  pageCount: number;
  onClose: () => void;
  onExport: (format: ExportFormat, scale?: number) => void;
  onExportBundle?: (format: ExportBundleFormat, scale?: number) => void;
}

const CURRENT_PAGE_ITEMS: ReadonlyArray<{ label: string; format: ExportFormat; scale?: number }> = [
  { label: "Download SVG", format: "svg" },
  { label: "Download PNG (1x)", format: "png", scale: 1.0 },
  { label: "Download PNG (2x HD)", format: "png", scale: 2.0 },
  { label: "Download Draw.io (.drawio)", format: "drawio" },
  { label: "Download Mermaid (.mmd)", format: "mermaid" }
];

const PROJECT_ITEMS: ReadonlyArray<{ label: string; format: ExportFormat }> = [
  { label: "Canonical YAML (.p2a.yaml)", format: "yaml" },
  { label: "Canonical JSON (.p2a.json)", format: "json" },
  { label: "Draw.io (All Pages)", format: "drawio_multipage" }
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
  onClose,
  onExport,
  onExportBundle
}) => (
  <div
    role="menu"
    aria-label="Export options"
    className="p2a-panel absolute right-0 z-50 mt-1 w-56 rounded-lg border py-1 shadow-lg"
  >
    <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
      Current Page
    </div>
    {CURRENT_PAGE_ITEMS.map((item) => (
      <button
        key={item.label}
        type="button"
        onClick={() => {
          onClose();
          onExport(item.format, item.scale);
        }}
        className="block w-full px-3 py-1.5 text-left text-xs text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)]"
      >
        {item.label}
      </button>
    ))}

    <div className="my-1 border-t border-[var(--p2a-border)]" />
    <div className="px-3 pt-1 pb-0.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
      Project &amp; All Pages
    </div>
    {PROJECT_ITEMS.map((item) => (
      <button
        key={item.label}
        type="button"
        onClick={() => {
          onClose();
          onExport(item.format);
        }}
        className="block w-full px-3 py-1.5 text-left text-xs text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)]"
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
              onExportBundle(item.format, item.scale);
            }}
            className="block w-full px-3 py-1.5 text-left text-xs text-[var(--p2a-text)] hover:bg-[var(--p2a-accent-bg)]"
          >
            {item.label}
          </button>
        ))
      : null}
  </div>
);
