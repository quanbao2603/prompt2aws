import React from "react";
import { ChevronDown, Download } from "lucide-react";

import type { ExportFormat } from "../../api/types";

interface ExportMenuProps {
  disabled: boolean;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onExport: (format: ExportFormat, scale?: number) => void;
}

const EXPORT_ITEMS: ReadonlyArray<{ label: string; format: ExportFormat; scale?: number }> = [
  { label: "Download SVG", format: "svg" },
  { label: "Download PNG (1x)", format: "png", scale: 1.0 },
  { label: "Download PNG (2x HD)", format: "png", scale: 2.0 },
  { label: "Download Draw.io (.drawio)", format: "drawio" },
  { label: "Download Mermaid (.mmd)", format: "mermaid" }
];

export const ExportMenu: React.FC<ExportMenuProps> = ({
  disabled,
  open,
  onToggle,
  onClose,
  onExport
}) => (
  <div className="relative shrink-0">
    <button
      type="button"
      disabled={disabled}
      onClick={onToggle}
      className="inline-flex h-7 shrink-0 items-center gap-1 whitespace-nowrap rounded bg-slate-700 px-2.5 text-xs font-medium text-slate-100 hover:bg-slate-600 disabled:opacity-40"
    >
      <Download className="h-3.5 w-3.5 shrink-0" />
      <span>Export</span>
      <ChevronDown className="h-3 w-3 shrink-0" />
    </button>
    {open ? (
      <div className="p2a-panel absolute right-0 z-50 mt-1 w-48 rounded-lg border py-1 shadow-lg">
        {EXPORT_ITEMS.map((item) => (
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
      </div>
    ) : null}
  </div>
);
