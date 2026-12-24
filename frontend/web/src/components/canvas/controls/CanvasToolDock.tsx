import React, { Suspense, lazy, useCallback, useRef, useState } from "react";

import type { AnnotationKind, ThemePreset } from "../../../api/types";
import { useOutsideClick } from "../../../hooks/useOutsideClick";
import type { NodeDisplayMode } from "../canvasContext";
import type { LeftDockPanel } from "./CanvasDockPanelMenu";
import { IcoCompass, IcoMap, IcoPanel, IcoPlay, IcoSliders, IcoTrash, IcoUndo, IcoUsers } from "../../SvgIcon";
import type { TourRevealTarget } from "../../tour/tourSteps";

export type { LeftDockPanel };

const CanvasDockPanelMenu = lazy(() =>
  import("./CanvasDockPanelMenu").then((m) => ({ default: m.CanvasDockPanelMenu }))
);
const CanvasDockSettingsMenu = lazy(() =>
  import("./CanvasDockSettingsMenu").then((m) => ({ default: m.CanvasDockSettingsMenu }))
);

const IcoLaser: React.FC<{ className?: string }> = ({ className }) => (
  <svg viewBox="0 0 16 16" className={className} fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d="M11.7 2.3a1.6 1.6 0 0 1 2.3 2.3L6 12.6 2.5 13.5l.9-3.5 8.3-7.7Z" />
    <path d="m9.8 4.2 2 2" />
  </svg>
);

interface CanvasToolDockProps {
  leftPanel: LeftDockPanel;
  showMiniMap: boolean;
  hasSelection: boolean;
  hasActiveDoc: boolean;
  laserActive?: boolean;
  onToggleLaser?: () => void;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  theme?: ThemePreset;
  onThemeChange?: (theme: ThemePreset) => void;
  onToggleLeftPanel: (panel: "ai" | "catalog" | "outline") => void;
  askPanelOpen?: boolean;
  onToggleAskPanel?: () => void;
  onAddAnnotation?: (kind: AnnotationKind) => void;
  onUndo: () => void;
  onRedo: () => void;
  onDeleteSelected: () => void;
  onAutoLayout: () => void;
  onClearPinsAutoLayout?: () => void;
  onFitView: () => void;
  onToggleMiniMap: () => void;
  onStartTour?: () => void;
  mcpPendingCount?: number;
  onOpenMcpInbox?: () => void;
  onOpenMcpToken?: () => void;
  updateAvailable?: boolean;
  updateLatestVersion?: string | null;
  onOpenUpdateModal?: () => void;
  awsImportOpen?: boolean;
  onOpenAwsImport?: () => void;
  onOpenMermaidImport?: () => void;
  ministackOpen?: boolean;
  onOpenMinistack?: () => void;
  nodeDisplayMode?: NodeDisplayMode;
  onNodeDisplayModeChange?: (mode: NodeDisplayMode) => void;
  animateEdges?: boolean;
  onToggleAnimateEdges?: () => void;
  playbackOpen?: boolean;
  onTogglePlayback?: () => void;
  tourReveal?: TourRevealTarget;
  collabOpen?: boolean;
  collabConnected?: boolean;
  onToggleCollab?: () => void;
  collabPopover?: React.ReactNode;
}

const HOV = "p2a-hov p2a-htxt";
const ACT = "p2a-act p2a-bg-a p2a-txt";

const DockBtn: React.FC<{
  testId?: string;
  label: string;
  title?: string;
  hideTooltip?: boolean;
  pressed?: boolean;
  disabled?: boolean;
  cls?: string;
  iconCls?: string;
  onClick: () => void;
  Icon: React.FC<{ className?: string }>;
}> = ({ testId, label, title = label, hideTooltip = false, pressed, disabled, cls = HOV, iconCls = "", onClick, Icon }) => (
  <span className="p2a-dock-item" data-tooltip={hideTooltip ? undefined : title}>
    <button type="button" data-testid={testId} aria-label={label} aria-pressed={pressed} disabled={disabled} onClick={onClick} className={`p2a-dock-btn ${cls}`}>
      <Icon className={`h-4 w-4 ${iconCls}`} />
    </button>
  </span>
);

export const CanvasToolDock: React.FC<CanvasToolDockProps> = ({
  leftPanel, showMiniMap, hasSelection, hasActiveDoc, laserActive = false, onToggleLaser, canUndo, canRedo, busy,
  theme = "system", onThemeChange,
  onToggleLeftPanel, askPanelOpen = false, onToggleAskPanel, onAddAnnotation, onUndo, onRedo, onDeleteSelected, onAutoLayout, onClearPinsAutoLayout,
  onFitView, onToggleMiniMap, onStartTour, mcpPendingCount = 0, onOpenMcpInbox, onOpenMcpToken,
  updateAvailable = false, updateLatestVersion = null, onOpenUpdateModal,
  awsImportOpen = false, onOpenAwsImport, onOpenMermaidImport, ministackOpen = false, onOpenMinistack, tourReveal = null,
  nodeDisplayMode = "icon", onNodeDisplayModeChange, animateEdges = false, onToggleAnimateEdges,
  playbackOpen = false, onTogglePlayback,
  collabOpen = false, collabConnected = false, onToggleCollab, collabPopover
}) => {
  const [annMenuOpen, setAnnMenuOpen] = useState(false);
  const [panelMenuOpen, setPanelMenuOpen] = useState(false);
  const [toolsMenuOpen, setToolsMenuOpen] = useState(false);
  const panelWrapRef = useRef<HTMLDivElement | null>(null);
  const toolsWrapRef = useRef<HTMLDivElement | null>(null);
  const closePanelMenu = useCallback(() => { setPanelMenuOpen(false); setAnnMenuOpen(false); }, []);
  const closeToolsMenu = useCallback(() => setToolsMenuOpen(false), []);
  const forcedPanel = tourReveal === "dock-panels" || tourReveal === "dock-panels-annotations";
  const forcedAnn = tourReveal === "dock-panels-annotations";
  const forcedTools = tourReveal === "dock-tools";
  const showPanelMenu = forcedPanel || panelMenuOpen;
  const showAnnMenu = forcedAnn || annMenuOpen;
  const showToolsMenu = forcedTools || toolsMenuOpen;
  useOutsideClick(panelWrapRef, panelMenuOpen && !forcedPanel, closePanelMenu, closePanelMenu);
  useOutsideClick(toolsWrapRef, toolsMenuOpen && !forcedTools, closeToolsMenu, closeToolsMenu);
  const panelOpen = leftPanel !== null || askPanelOpen || awsImportOpen || ministackOpen;
  const closeAllMenus = () => { closePanelMenu(); setToolsMenuOpen(false); };

  return (
    <aside
      aria-label="Canvas tool dock"
      data-testid="canvas-tool-dock"
      style={{ transform: "translateY(-50%)" }}
      className="p2a-drawer p2a-sh pointer-events-auto absolute top-1/2 left-3 z-40 flex flex-col items-center gap-1 rounded-2xl border p-1.5 p2a-sub"
    >
      <div ref={panelWrapRef} className="relative">
        <DockBtn
          testId="dock-panel"
          label="Panels"
          title="Panels"
          hideTooltip={showPanelMenu}
          pressed={panelOpen || showPanelMenu}
          onClick={() => { setAnnMenuOpen(false); setToolsMenuOpen(false); setPanelMenuOpen((v) => !v); }}
          cls={panelOpen || showPanelMenu ? ACT : HOV}
          Icon={IcoPanel}
        />
        {showPanelMenu ? (
          <Suspense fallback={null}>
            <CanvasDockPanelMenu
              leftPanel={leftPanel}
              askPanelOpen={askPanelOpen}
              awsImportOpen={awsImportOpen}
              ministackOpen={ministackOpen}
              hasActiveDoc={hasActiveDoc}
              busy={busy}
              annMenuOpen={showAnnMenu}
              onToggleAnnMenu={() => setAnnMenuOpen((v) => !v)}
              onClosePanelMenu={closePanelMenu}
              onToggleLeftPanel={onToggleLeftPanel}
              onToggleAskPanel={onToggleAskPanel}
              onAddAnnotation={onAddAnnotation}
              onOpenAwsImport={onOpenAwsImport}
              onOpenMermaidImport={onOpenMermaidImport}
              onOpenMinistack={onOpenMinistack}
            />
          </Suspense>
        ) : null}
      </div>
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      <div data-testid="dock-edit-group" className="flex flex-col items-center gap-1">
        <DockBtn label="Undo" title="Undo (Ctrl+Z)" disabled={!canUndo || busy} onClick={onUndo} Icon={IcoUndo} />
        <DockBtn label="Redo" title="Redo (Ctrl+Y)" disabled={!canRedo || busy} onClick={onRedo} Icon={IcoUndo} iconCls="p2a-flip" />
        {onToggleLaser ? (
          <DockBtn
            testId="dock-laser"
            label="Laser Pointer"
            title={laserActive ? "Laser Pointer: ON (L / Esc)" : "Laser Pointer (L)"}
            pressed={laserActive}
            onClick={() => { closeAllMenus(); onToggleLaser(); }}
            cls={laserActive ? "border p2a-btn-danger" : HOV}
            iconCls={laserActive ? "p2a-terr" : ""}
            Icon={IcoLaser}
          />
        ) : null}
        <DockBtn testId="dock-delete" label="Delete selected element" title="Delete (Del)" disabled={!hasSelection || busy} onClick={onDeleteSelected} cls="p2a-hdng" Icon={IcoTrash} />
      </div>
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      <div data-testid="dock-view-group" className="flex flex-col items-center gap-1">
        <DockBtn testId="dock-minimap" label="Toggle MiniMap" title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"} pressed={showMiniMap} onClick={onToggleMiniMap} cls={showMiniMap ? "border p2a-btn-accent" : "p2a-twarn p2a-hacc"} Icon={IcoMap} />
        {onTogglePlayback ? (
          <DockBtn
            testId="dock-playback"
            label="Traffic Playback"
            title={playbackOpen ? "Stop Traffic Playback" : "Traffic Playback"}
            pressed={playbackOpen}
            disabled={!hasActiveDoc}
            onClick={() => { closeAllMenus(); onTogglePlayback(); }}
            cls={playbackOpen ? "border border-emerald-500 bg-emerald-600/20 p2a-tok" : HOV}
            iconCls={playbackOpen ? "text-emerald-400" : ""}
            Icon={IcoPlay}
          />
        ) : null}
      </div>
      {onToggleCollab ? (
        <div className="relative">
          <DockBtn
            testId="dock-collab"
            label="Realtime Collaboration"
            title="Realtime Collaboration"
            hideTooltip={collabOpen}
            pressed={collabOpen}
            onClick={() => { closeAllMenus(); onToggleCollab(); }}
            cls={collabOpen ? "border p2a-btn-accent" : collabConnected ? "border border-emerald-500 p2a-tok" : HOV}
            iconCls={collabConnected ? "text-emerald-400" : ""}
            Icon={IcoUsers}
          />
          {collabConnected ? (
            <span data-testid="dock-collab-live-dot" aria-hidden="true" className="pointer-events-none absolute top-0.5 right-0.5 h-2 w-2 rounded-full bg-emerald-400 ring-2 ring-slate-900" />
          ) : null}
          {collabPopover ?? null}
        </div>
      ) : null}
      {onStartTour ? <DockBtn testId="dock-tour-guide" label="Start interactive tour guide" title="Tour Guide" onClick={() => { closeAllMenus(); onStartTour(); }} cls="p2a-twarn p2a-hacc" iconCls="p2a-aws" Icon={IcoCompass} /> : null}
      <div ref={toolsWrapRef} data-testid="tour-target-settings" className="relative">
        <DockBtn
          testId="dock-tools"
          label="Setting"
          title="Setting"
          hideTooltip={showToolsMenu}
          pressed={showToolsMenu}
          onClick={() => { setPanelMenuOpen(false); setAnnMenuOpen(false); setToolsMenuOpen((v) => !v); }}
          cls={showToolsMenu ? ACT : HOV}
          Icon={IcoSliders}
        />
        {mcpPendingCount > 0 ? (
          <span
            data-testid="dock-tools-mcp-badge"
            className="p2a-bg-aws pointer-events-none absolute -top-1 -right-1 flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[10px] leading-none font-bold"
          >
            {mcpPendingCount}
          </span>
        ) : updateAvailable ? (
          <span
            data-testid="dock-tools-update-dot"
            aria-hidden="true"
            className="pointer-events-none absolute top-0.5 right-0.5 h-2 w-2 rounded-full bg-emerald-400 ring-2 ring-slate-900"
          />
        ) : null}
        {showToolsMenu ? (
          <Suspense fallback={null}>
            <CanvasDockSettingsMenu
              hasActiveDoc={hasActiveDoc}
              busy={busy}
              theme={theme}
              onThemeChange={onThemeChange}
              onCloseToolsMenu={closeToolsMenu}
              onAutoLayout={onAutoLayout}
              onClearPinsAutoLayout={onClearPinsAutoLayout}
              onFitView={onFitView}
              mcpPendingCount={mcpPendingCount}
              onOpenMcpInbox={onOpenMcpInbox}
              onOpenMcpToken={onOpenMcpToken}
              updateAvailable={updateAvailable}
              updateLatestVersion={updateLatestVersion}
              onOpenUpdateModal={onOpenUpdateModal}
              nodeDisplayMode={nodeDisplayMode}
              onNodeDisplayModeChange={onNodeDisplayModeChange}
              animateEdges={animateEdges}
              onToggleAnimateEdges={onToggleAnimateEdges}
            />
          </Suspense>
        ) : null}
      </div>
    </aside>
  );
};
