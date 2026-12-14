import React, { useEffect } from "react";

import { ModalShell } from "./ModalShell";
import { IcoSliders } from "./SvgIcon";

interface ShortcutsModalProps {
  open: boolean;
  onClose: () => void;
}

const SHORTCUT_GROUPS: Array<{ title: string; items: Array<[string, string]> }> = [
  {
    title: "Canvas & Editing",
    items: [
      ["Double-click label", "Inline rename"],
      ["Ctrl / Cmd + Z", "Undo"],
      ["Ctrl / Cmd + Shift + Z / Y", "Redo"],
      ["Ctrl / Cmd + A", "Select all"],
      ["Arrow / Shift + Arrow", "Nudge (2px / 20px)"],
      ["Ctrl / Cmd + C / V", "Copy / Paste"],
      ["Ctrl / Cmd + D", "Duplicate"],
      ["Del / Backspace", "Delete"]
    ]
  },
  {
    title: "Navigation & Help",
    items: [
      ["Ctrl / Cmd + K", "Quick search"],
      ["Ctrl / Cmd + 0", "Fit to view"],
      ["Ctrl / Cmd + + / -", "Zoom in / out"],
      ["Space + Drag / Ctrl + Drag", "Pan canvas"],
      ["?", "Shortcuts"],
      ["Esc", "Cancel / Close"]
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
    <ModalShell
      open={open}
      onClose={onClose}
      ariaLabel="Keyboard Shortcuts"
      closeLabel="Close keyboard shortcuts"
      testId="shortcuts-modal"
      maxWidth="max-w-md"
      drawer
      icon={<IcoSliders className="h-4 w-4 p2a-aws" />}
      title="Keyboard Shortcuts"
    >
      <div className="p2a-s3 overflow-y-auto p-4 text-xs">
          {SHORTCUT_GROUPS.map((group) => (
            <div key={group.title}>
              <div className="p2a-sec-hdr mb-1.5">
                {group.title}
              </div>
              <div className="p2a-s1">
                {group.items.map(([keys, desc]) => (
                  <div
                    key={keys}
                    className="flex items-center justify-between gap-2 rounded-lg border p2a-bdr-s px-2.5 py-1.5"
                  >
                    <span className="p2a-sub">{desc}</span>
                    <kbd className="p2a-chip shrink-0 font-mono p2a-txt">
                      {keys}
                    </kbd>
                  </div>
                ))}
              </div>
            </div>
          ))}
      </div>
    </ModalShell>
  );
};

export default ShortcutsModal;
