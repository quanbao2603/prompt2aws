import React from "react";

import type { ThemePreset } from "../../api/types";
import { IcoChevron, IcoSliders } from "../SvgIcon";
import { SettingsDropdown } from "./SettingsDropdown";

interface SettingsMenuProps {
  activeDocId: string;
  revision: number;
  theme: ThemePreset;
  open: boolean;
  onToggle: () => void;
  onClose: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
}

export const SettingsMenu: React.FC<SettingsMenuProps> = ({ open, revision, onToggle, ...rest }) => (
  <div className="relative shrink-0">
    <button
      type="button"
      aria-label="Workspace settings, theme and history"
      title="Theme, Version History & BYOK Settings"
      onClick={onToggle}
      className="p2a-tbtn p2a-tbtn-slate px-2"
    >
      <IcoSliders className="h-3.5 w-3.5 shrink-0" />
      <span className="hidden md:inline">r{revision}</span>
      <IcoChevron className="h-3 w-3 shrink-0" />
    </button>
    {open ? <SettingsDropdown revision={revision} {...rest} /> : null}
  </div>
);
