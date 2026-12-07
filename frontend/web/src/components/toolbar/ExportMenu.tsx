import React, { Suspense, lazy } from "react";
import { ChevronDown, Download } from "lucide-react";

import type { ExportBundleFormat, ExportFormat } from "../../api/types";

const ExportDropdown = lazy(() =>
  import("./ExportDropdown").then((m) => ({ default: m.ExportDropdown }))
);

interface ExportMenuProps {
  disabled: boolean;
  open: boolean;
  pageCount?: number;
  onToggle: () => void;
  onClose: () => void;
  onExport: (format: ExportFormat, scale?: number) => void;
  onExportBundle?: (format: ExportBundleFormat, scale?: number) => void;
}

export const ExportMenu: React.FC<ExportMenuProps> = ({
  disabled,
  open,
  pageCount = 1,
  onToggle,
  onClose,
  onExport,
  onExportBundle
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
      <Suspense fallback={null}>
        <ExportDropdown
          pageCount={pageCount}
          onClose={onClose}
          onExport={onExport}
          onExportBundle={onExportBundle}
        />
      </Suspense>
    ) : null}
  </div>
);
