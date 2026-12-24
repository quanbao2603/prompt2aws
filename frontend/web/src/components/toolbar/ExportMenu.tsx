import React, { Suspense, lazy, useState } from "react";

import type { CopyableExportFormat, ExportBundleFormat, ExportFormat, ExportThemePreset } from "../../api/types";
import { IcoChevron, IcoDownload } from "../SvgIcon";
import type { ExportThemeSelection } from "./ExportDropdown";

const ExportDropdown = lazy(() =>
  import("./ExportDropdown").then((m) => ({ default: m.ExportDropdown }))
);

interface ExportMenuProps {
  disabled: boolean;
  open: boolean;
  pageCount?: number;
  onToggle: () => void;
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

export const ExportMenu: React.FC<ExportMenuProps> = ({
  disabled,
  open,
  pageCount = 1,
  onToggle,
  onClose,
  onExport,
  onExportBundle,
  onCopyExport,
  onOpenArchitectureSpec
}) => {
  const [selectedTheme, setSelectedTheme] = useState<ExportThemeSelection>("match_canvas");

  return (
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
            selectedTheme={selectedTheme}
            onSelectTheme={setSelectedTheme}
            onClose={onClose}
            onExport={onExport}
            onExportBundle={onExportBundle}
            onCopyExport={onCopyExport}
            onOpenArchitectureSpec={onOpenArchitectureSpec}
          />
        </Suspense>
      ) : null}
    </div>
  );
};
