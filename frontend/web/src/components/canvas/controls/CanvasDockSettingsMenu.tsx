import React from "react";

import type { ThemePreset } from "../../../api/types";
import type { NodeDisplayMode } from "../canvasContext";
import {
  IcoAutoLayout,
  IcoFit,
  IcoHistory,
  IcoLock,
  IcoMoon,
  IcoRefresh,
  IcoSliders,
  IcoSun
} from "../../SvgIcon";

const THEME_OPTIONS: ReadonlyArray<{ id: ThemePreset; label: string; Icon: React.FC<{ className?: string }> }> = [
  { id: "light", label: "Light", Icon: IcoSun },
  { id: "dark", label: "Dark", Icon: IcoMoon },
  { id: "system", label: "System", Icon: IcoSliders }
];

export interface CanvasDockSettingsMenuProps {
  hasActiveDoc: boolean;
  busy: boolean;
  theme: ThemePreset;
  onThemeChange?: (theme: ThemePreset) => void;
  onCloseToolsMenu: () => void;
  onAutoLayout: () => void;
  onClearPinsAutoLayout?: () => void;
  onFitView: () => void;
  mcpPendingCount: number;
  onOpenMcpInbox?: () => void;
  onOpenMcpToken?: () => void;
  updateAvailable?: boolean;
  updateLatestVersion?: string | null;
  onOpenUpdateModal?: () => void;
  nodeDisplayMode: NodeDisplayMode;
  onNodeDisplayModeChange?: (mode: NodeDisplayMode) => void;
  animateEdges: boolean;
  onToggleAnimateEdges?: () => void;
}

export const CanvasDockSettingsMenu: React.FC<CanvasDockSettingsMenuProps> = ({
  hasActiveDoc,
  busy,
  theme,
  onThemeChange,
  onCloseToolsMenu,
  onAutoLayout,
  onClearPinsAutoLayout,
  onFitView,
  mcpPendingCount,
  onOpenMcpInbox,
  onOpenMcpToken,
  updateAvailable = false,
  updateLatestVersion = null,
  onOpenUpdateModal,
  nodeDisplayMode,
  onNodeDisplayModeChange,
  animateEdges,
  onToggleAnimateEdges
}) => (
  <div
    role="menu"
    aria-label="Setting menu"
    data-testid="tools-menu"
    className="p2a-drawer p2a-sh absolute bottom-0 left-full z-50 ml-3.5 w-64 overflow-hidden rounded-2xl border py-1.5"
  >
    <div className="p2a-bdr p2a-muted border-b px-4 py-2 text-[11px] font-bold tracking-wider uppercase">Setting</div>
    <div data-testid="tools-menu-layout" className="py-1">
      <button type="button" role="menuitem" data-testid="dock-auto-layout" aria-label="Auto layout architecture" disabled={!hasActiveDoc || busy} onClick={() => { onCloseToolsMenu(); onAutoLayout(); }} className="p2a-dock-row p2a-hov p2a-txt">
        <IcoAutoLayout className="p2a-tok h-4 w-4 shrink-0" /><span className="flex-1">Auto Layout</span>
      </button>
      {onClearPinsAutoLayout ? (
        <button type="button" role="menuitem" data-testid="clear-pins-btn" aria-label="Clear Pins Only" disabled={!hasActiveDoc || busy} onClick={() => { onCloseToolsMenu(); onClearPinsAutoLayout(); }} className="p2a-dock-row p2a-hov p2a-txt">
          <IcoRefresh className="p2a-sub h-4 w-4 shrink-0" /><span className="flex-1">Clear Pins</span>
        </button>
      ) : null}
      <button type="button" role="menuitem" data-testid="dock-fit-view" aria-label="Fit architecture to view" disabled={!hasActiveDoc} onClick={() => { onCloseToolsMenu(); onFitView(); }} className="p2a-dock-row p2a-hov p2a-txt">
        <IcoFit className="p2a-sub h-4 w-4 shrink-0" /><span className="flex-1">Fit View</span>
        <span className="p2a-muted font-mono text-[11px] font-normal">Ctrl+0</span>
      </button>
    </div>
    {onOpenMcpInbox || onOpenMcpToken || onNodeDisplayModeChange || onToggleAnimateEdges || onThemeChange ? (
      <div data-testid="tools-menu-mcp-theme">
        {onNodeDisplayModeChange || onToggleAnimateEdges ? (
          <div className="p2a-bdr border-t px-3 pt-2 pb-2">
            <div className="p2a-sec-hdr mb-1.5 px-1">Display</div>
            {onNodeDisplayModeChange ? (
              <div className="mb-2 flex items-center justify-between gap-2">
                <span className="p2a-sub text-[12px]">Node View</span>
                <div className="p2a-bg-ch inline-flex rounded-lg p-0.5" role="radiogroup" aria-label="Node display mode">
                  {(["icon", "card"] as const).map((mode) => (
                    <button
                      key={mode}
                      type="button"
                      role="radio"
                      aria-checked={nodeDisplayMode === mode}
                      data-testid={`node-display-mode-${mode}`}
                      onClick={() => onNodeDisplayModeChange(mode)}
                      className={`rounded-md px-2 py-0.5 text-[11px] font-medium capitalize ${
                        nodeDisplayMode === mode ? "p2a-navy" : "p2a-sub p2a-hov p2a-htxt"
                      }`}
                    >
                      {mode === "icon" ? "Icon" : "Card"}
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
            {onToggleAnimateEdges ? (
              <button
                type="button"
                role="switch"
                aria-checked={animateEdges}
                data-testid="toggle-animated-edges"
                onClick={onToggleAnimateEdges}
                className="p2a-dock-row p2a-hov p2a-txt w-full justify-between rounded-lg px-1.5 py-1"
              >
                <span className="text-[12px]">Animated Connectors</span>
                <span
                  className={`rounded px-1.5 py-0.5 text-[10px] font-bold ${
                    animateEdges ? "bg-emerald-600 text-white" : "p2a-bg-ch p2a-muted"
                  }`}
                >
                  {animateEdges ? "ON" : "OFF"}
                </span>
              </button>
            ) : null}
          </div>
        ) : null}
        {onOpenMcpInbox || onOpenMcpToken ? (
          <div className="p2a-bdr border-t py-1">
            {onOpenMcpInbox ? (
              <button type="button" role="menuitem" data-testid="mcp-inbox-button" aria-label={`MCP Approval Inbox (${mcpPendingCount} pending)`} onClick={() => { onCloseToolsMenu(); onOpenMcpInbox(); }} className="p2a-dock-row p2a-hov p2a-txt">
                <IcoHistory className="p2a-tind h-4 w-4 shrink-0" /><span className="flex-1">MCP Approval Inbox</span>
                {mcpPendingCount > 0 ? <span className="p2a-bg-aws rounded-full px-1.5 p2a-xs font-bold">{mcpPendingCount}</span> : null}
              </button>
            ) : null}
            {onOpenMcpToken ? (
              <button type="button" role="menuitem" data-testid="settings-mcp-token-btn" onClick={() => { onCloseToolsMenu(); onOpenMcpToken(); }} className="p2a-dock-row p2a-hov p2a-txt">
                <IcoLock className="p2a-aws h-4 w-4 shrink-0" /><span className="flex-1">MCP HTTP Endpoint &amp; Token</span>
              </button>
            ) : null}
            {onOpenUpdateModal ? (
              <button type="button" role="menuitem" data-testid="settings-update-btn" onClick={() => { onCloseToolsMenu(); onOpenUpdateModal(); }} className="p2a-dock-row p2a-hov p2a-txt">
                <IcoRefresh className="p2a-tok h-4 w-4 shrink-0" /><span className="flex-1">Check for Updates</span>
                {updateAvailable && updateLatestVersion ? (
                  <span className="p2a-badge-success rounded px-1.5 p2a-xs font-bold">{updateLatestVersion}</span>
                ) : null}
              </button>
            ) : null}
          </div>
        ) : null}
        {onThemeChange ? (
          <div className="p2a-bdr border-t px-3 pt-2 pb-2">
            <div className="p2a-sec-hdr mb-1.5 px-1">Appearance</div>
            <div role="radiogroup" aria-label="Canvas theme" className="p2a-bg-ch grid grid-cols-3 gap-1 rounded-xl p-1">
              {THEME_OPTIONS.map(({ id, label, Icon }) => (
                <button key={id} type="button" role="radio" aria-checked={theme === id} onClick={() => onThemeChange(id)} className={`p2a-tr flex flex-col items-center justify-center gap-0.5 rounded-lg py-1.5 p2a-sm font-medium ${theme === id ? "p2a-navy" : "p2a-sub p2a-hov p2a-htxt"}`}>
                  <Icon className="h-3.5 w-3.5" /><span>{label}</span>
                </button>
              ))}
            </div>
          </div>
        ) : null}
      </div>
    ) : null}
  </div>
);
