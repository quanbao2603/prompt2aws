import React, { useEffect } from "react";
import { Keyboard, X } from "lucide-react";

interface ShortcutsModalProps {
  open: boolean;
  onClose: () => void;
}

const SHORTCUT_GROUPS: Array<{ title: string; items: Array<[string, string]> }> = [
  {
    title: "Canvas & Editing",
    items: [
      ["Double-click label", "Inline rename node, container, or edge"],
      ["Ctrl / Cmd + Z", "Undo last committed change"],
      ["Ctrl / Cmd + Shift + Z", "Redo change"],
      ["Ctrl / Cmd + C / V", "Copy / Paste across pages"],
      ["Ctrl / Cmd + D", "Duplicate selected elements"],
      ["Del / Backspace", "Delete selected elements"]
    ]
  },
  {
    title: "Navigation & Help",
    items: [
      ["Ctrl / Cmd + K", "Quick search elements"],
      ["Ctrl + Drag", "Pan canvas"],
      ["?", "Toggle keyboard shortcuts"],
      ["Esc", "Cancel edit or close modal"]
    ]
  }
];

export const ShortcutsModal: React.FC<ShortcutsModalProps> = ({ open, onClose }) => {
  useEffect(() => {
    if (!open) return undefined;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-label="Keyboard Shortcuts"
      data-testid="shortcuts-modal"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-950/60 p-4 backdrop-blur-xs"
    >
      <div className="p2a-drawer w-full max-w-md rounded-2xl border p-4 shadow-2xl">
        <div className="mb-3 flex items-center justify-between border-b border-[var(--p2a-border)] pb-2.5">
          <div className="flex items-center gap-2 text-sm font-bold text-[var(--p2a-text)]">
            <Keyboard className="h-4 w-4 text-[#FF9900]" />
            <span>Keyboard Shortcuts</span>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label="Close keyboard shortcuts"
            className="rounded-lg p-1 text-[var(--p2a-text-muted)] hover:bg-[var(--p2a-surface-hover)]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="space-y-3 text-xs">
          {SHORTCUT_GROUPS.map((group) => (
            <div key={group.title}>
              <div className="mb-1.5 text-[10px] font-bold uppercase tracking-wider text-[var(--p2a-text-muted)]">
                {group.title}
              </div>
              <div className="space-y-1">
                {group.items.map(([keys, desc]) => (
                  <div
                    key={keys}
                    className="flex items-center justify-between gap-2 rounded-lg border border-[var(--p2a-border-subtle)] px-2.5 py-1.5"
                  >
                    <span className="text-[var(--p2a-text-secondary)]">{desc}</span>
                    <kbd className="shrink-0 rounded bg-[var(--p2a-surface-chip)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--p2a-text)]">
                      {keys}
                    </kbd>
                  </div>
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
};

export default ShortcutsModal;
