import React from "react";

import type { AlignMode } from "../../../canvas/patches/clipboardAlign";
import { IcoAlignCenter, IcoAlignStart, IcoCopy, IcoDistributeH, IcoDistributeV } from "../../SvgIcon";

export interface SelectionAlignBarProps {
  selectedCount: number;
  busy?: boolean;
  onAlign: (mode: AlignMode) => void;
  onDuplicate?: () => void;
}

const ALIGN_ACTIONS: ReadonlyArray<{
  mode: AlignMode;
  label: string;
  short: string;
  Icon: React.FC<{ className?: string; style?: React.CSSProperties }>;
  deg?: number;
  minCount?: number;
}> = [
  { mode: "left", label: "Align Left", short: "Left", Icon: IcoAlignStart },
  { mode: "center_h", label: "Align Center Horizontal", short: "Center H", Icon: IcoAlignCenter },
  { mode: "right", label: "Align Right", short: "Right", Icon: IcoAlignStart, deg: 180 },
  { mode: "top", label: "Align Top", short: "Top", Icon: IcoAlignStart, deg: 90 },
  { mode: "middle_v", label: "Align Middle Vertical", short: "Middle V", Icon: IcoAlignCenter, deg: 90 },
  { mode: "bottom", label: "Align Bottom", short: "Bottom", Icon: IcoAlignStart, deg: -90 },
  { mode: "distribute_h", label: "Distribute Horizontally (select 3+ items)", short: "Distribute H", Icon: IcoDistributeH, minCount: 3 },
  { mode: "distribute_v", label: "Distribute Vertically (select 3+ items)", short: "Distribute V", Icon: IcoDistributeV, minCount: 3 }
];

export const SelectionAlignBar: React.FC<SelectionAlignBarProps> = ({
  selectedCount,
  busy = false,
  onAlign,
  onDuplicate
}) => {
  if (selectedCount < 2) return null;

  return (
    <div
      role="toolbar"
      aria-label="Multi-selection alignment tools"
      data-testid="selection-align-bar"
      style={{ transform: "translateX(-50%)" }}
      className="p2a-drawer p2a-sh pointer-events-auto absolute top-3 left-1/2 z-20 flex items-center gap-1 rounded-full border px-2.5 py-1 text-xs"
    >
      <span className="mr-1 p2a-xs font-semibold p2a-muted">
        {selectedCount} selected
      </span>
      {ALIGN_ACTIONS.map(({ mode, label, short, Icon, deg, minCount }) => (
        <React.Fragment key={mode}>
          {mode === "distribute_h" ? <div className="mx-0.5 h-4 w-px p2a-bg-b" /> : null}
          <button
            type="button"
            disabled={busy || (minCount !== undefined && selectedCount < minCount)}
            aria-label={label}
            title={label}
            data-testid={`align-${mode}`}
            onClick={() => onAlign(mode)}
            className="p2a-btn-card h-6 rounded-full border-transparent bg-transparent px-2 p2a-sm"
          >
            <Icon className="h-3.5 w-3.5" style={deg ? { transform: `rotate(${deg}deg)` } : undefined} />
            <span className="hidden sm:inline">{short}</span>
          </button>
        </React.Fragment>
      ))}
      {onDuplicate ? (
        <>
          <div className="mx-0.5 h-4 w-px p2a-bg-b" />
          <button
            type="button"
            disabled={busy}
            aria-label="Duplicate selection"
            title="Duplicate (Ctrl+D)"
            data-testid="align-duplicate-btn"
            onClick={onDuplicate}
            className="p2a-btn-card h-6 rounded-full border-transparent bg-transparent px-2 p2a-sm"
          >
            <IcoCopy className="h-3 w-3" />
            <span className="hidden md:inline">Duplicate</span>
          </button>
        </>
      ) : null}
    </div>
  );
};

export default SelectionAlignBar;
