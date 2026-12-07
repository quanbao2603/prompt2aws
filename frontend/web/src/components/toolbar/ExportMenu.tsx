import React, { Suspense, lazy } from "react";

import type { ExportBundleFormat, ExportFormat } from "../../api/types";
import { IcoChevron, IcoDownload } from "../SvgIcon";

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
      className="p2a-tbtn p2a-tbtn-slate"
    >
      <IcoDownload className="h-3.5 w-3.5 shrink-0" />
      <span>Export</span>
      <IcoChevron className="h-3 w-3 shrink-0" />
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
