import React from "react";
import {
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignStartHorizontal,
  AlignStartVertical,
  Copy
} from "lucide-react";

import type { AlignMode } from "../../canvas/clipboardAlign";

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
  Icon: React.FC<{ className?: string }>;
}> = [
  { mode: "left", label: "Align Left", short: "Left", Icon: AlignStartVertical },
  { mode: "center_h", label: "Align Center Horizontal", short: "Center H", Icon: AlignCenterVertical },
  { mode: "right", label: "Align Right", short: "Right", Icon: AlignEndVertical },
  { mode: "top", label: "Align Top", short: "Top", Icon: AlignStartHorizontal },
  { mode: "middle_v", label: "Align Middle Vertical", short: "Middle V", Icon: AlignCenterHorizontal },
  { mode: "bottom", label: "Align Bottom", short: "Bottom", Icon: AlignEndHorizontal }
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
      className="p2a-drawer pointer-events-auto absolute top-3 left-1/2 z-20 flex -translate-x-1/2 items-center gap-1 rounded-full border px-2.5 py-1 text-xs shadow-xl backdrop-blur-md"
    >
      <span className="mr-1 text-[10px] font-semibold text-[var(--p2a-text-muted)]">
        {selectedCount} selected
      </span>
      {ALIGN_ACTIONS.map(({ mode, label, short, Icon }) => (
        <button
          key={mode}
          type="button"
          disabled={busy}
          aria-label={label}
          title={label}
          data-testid={`align-${mode}`}
          onClick={() => onAlign(mode)}
          className="inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11px] font-medium text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)] disabled:opacity-40"
        >
          <Icon className="h-3.5 w-3.5" />
          <span className="hidden sm:inline">{short}</span>
        </button>
      ))}
      {onDuplicate ? (
        <>
          <div className="mx-0.5 h-4 w-px bg-[var(--p2a-border)]" />
          <button
            type="button"
            disabled={busy}
            aria-label="Duplicate selection"
            title="Duplicate (Ctrl+D)"
            data-testid="align-duplicate-btn"
            onClick={onDuplicate}
            className="inline-flex h-6 items-center gap-1 rounded-full px-2 text-[11px] font-medium text-[var(--p2a-text-secondary)] hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)] disabled:opacity-40"
          >
            <Copy className="h-3 w-3" />
            <span className="hidden md:inline">Duplicate</span>
          </button>
        </>
      ) : null}
    </div>
  );
};

export default SelectionAlignBar;
