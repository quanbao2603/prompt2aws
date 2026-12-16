import React from "react";

import { IcoHistory, IcoLock, IcoSliders } from "../SvgIcon";

export interface SettingsDropdownProps {
  activeDocId: string;
  revision: number;
  onClose: () => void;
  onOpenVersions: () => void;
  onToggleAiDrawer: () => void;
  onOpenShortcuts?: () => void;
  onOpenMcpToken?: () => void;
}

export const SettingsDropdown: React.FC<SettingsDropdownProps> = ({
  activeDocId, revision, onClose, onOpenVersions, onToggleAiDrawer, onOpenShortcuts, onOpenMcpToken
}) => (
  <div className="p2a-panel p2a-sh absolute right-0 z-50 mt-1 w-60 rounded-lg border py-1.5">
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
