import React from "react";

import type { ThemePreset } from "../../api/types";
import { IcoHistory, IcoLock, IcoMoon, IcoSliders, IcoSun } from "../SvgIcon";

export interface SettingsDropdownProps {
  activeDocId: string;
  revision: number;
  theme: ThemePreset;
  onClose: () => void;
  onThemeChange: (theme: ThemePreset) => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
  onOpenMcpToken?: () => void;
}

const THEME_OPTIONS = [
  ["light", "Light", IcoSun],
  ["dark", "Dark", IcoMoon],
  ["system", "System", IcoSliders]
] as const;

export const SettingsDropdown: React.FC<SettingsDropdownProps> = ({
  activeDocId, revision, theme, onClose, onThemeChange, onOpenVersions, onToggleAiDrawer, onOpenShortcuts, onOpenMcpToken
}) => (
  <div className="p2a-panel p2a-sh absolute right-0 z-50 mt-1 w-60 rounded-lg border py-1.5">
    <div className="p2a-sec-hdr px-3 pb-1">Appearance</div>
    <div role="radiogroup" aria-label="Canvas theme" className="mx-2 mb-1.5 grid grid-cols-3 gap-1 rounded-lg p2a-bg-ch p-1">
      {THEME_OPTIONS.map(([id, label, Icon]) => (
        <button
          key={id} type="button" role="radio" aria-checked={theme === id} onClick={() => onThemeChange(id)}
          className={`p2a-tr flex flex-col items-center justify-center gap-0.5 rounded-md py-1.5 p2a-sm font-medium ${
            theme === id ? "p2a-navy" : "p2a-sub p2a-hov p2a-htxt"
          }`}
        >
          <Icon className="h-3.5 w-3.5" />
          <span>{label}</span>
        </button>
      ))}
    </div>
    <div className="my-1 border-t p2a-bdr-s" />
    <button type="button" disabled={!activeDocId} onClick={() => { onClose(); onOpenVersions(); }} className="p2a-mitem justify-between">
      <span className="inline-flex items-center gap-2 font-medium"><IcoHistory className="h-3.5 w-3.5 p2a-muted" />Version History</span>
      <span className="p2a-chip">r{revision}</span>
    </button>
    <button type="button" onClick={() => { onClose(); onToggleAiDrawer(); }} className="p2a-mitem gap-2 font-medium">
      <IcoLock className="h-3.5 w-3.5 p2a-muted" />
      Toggle AI / BYOK Panel
    </button>
    {onOpenMcpToken ? (
      <button type="button" data-testid="settings-mcp-token-btn" onClick={() => { onClose(); onOpenMcpToken(); }} className="p2a-mitem gap-2 font-medium">
        <IcoLock className="h-3.5 w-3.5 p2a-muted" />
        MCP HTTP Endpoint &amp; Token
      </button>
    ) : null}
    {onOpenShortcuts ? (
      <button type="button" data-testid="settings-shortcuts-btn" onClick={() => { onClose(); onOpenShortcuts(); }} className="p2a-mitem justify-between font-medium">
        <span className="inline-flex items-center gap-2"><IcoSliders className="h-3.5 w-3.5 p2a-muted" />Keyboard Shortcuts</span>
        <kbd className="p2a-chip font-mono">?</kbd>
      </button>
    ) : null}
  </div>
);

export default SettingsDropdown;
