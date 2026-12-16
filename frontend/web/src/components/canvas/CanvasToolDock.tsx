import React, { Suspense, lazy, useCallback, useRef, useState } from "react";

import type { AnnotationKind, ThemePreset } from "../../api/types";
import { useOutsideClick } from "../../hooks/useOutsideClick";
import { IcoAutoLayout, IcoCompass, IcoFit, IcoGrid, IcoLayers, IcoMap, IcoMoon, IcoNote, IcoPanel, IcoRefresh, IcoServer, IcoSliders, IcoSparkles, IcoSun, IcoTrash, IcoUndo } from "../SvgIcon";

const AnnotationAddMenu = lazy(() => import("./AnnotationAddMenu"));

export type LeftDockPanel = "ai" | "catalog" | "outline" | null;

const THEME_OPTIONS: ReadonlyArray<{ id: ThemePreset; label: string; Icon: React.FC<{ className?: string }> }> = [
  { id: "light", label: "Light", Icon: IcoSun },
  { id: "dark", label: "Dark", Icon: IcoMoon },
  { id: "system", label: "System", Icon: IcoSliders }
];

const PANEL_ITEMS: ReadonlyArray<{
  id: "catalog" | "outline";
  label: string;
  Icon: React.FC<{ className?: string }>;
  iconCls: string;
}> = [
  { id: "catalog", label: "AWS Catalog", Icon: IcoServer, iconCls: "p2a-tok" },
  { id: "outline", label: "Outline", Icon: IcoLayers, iconCls: "p2a-tind" }
];

interface CanvasToolDockProps {
  leftPanel: LeftDockPanel;
  showMiniMap: boolean;
  snapToGrid?: boolean;
  hasSelection: boolean;
  inspectorOpen?: boolean;
  hasActiveDoc: boolean;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  theme?: ThemePreset;
  onThemeChange?: (theme: ThemePreset) => void;
  onToggleLeftPanel: (panel: "ai" | "catalog" | "outline") => void;
  onAddAnnotation?: (kind: AnnotationKind) => void;
  onUndo: () => void;
  onRedo: () => void;
  onDeleteSelected: () => void;
  onAutoLayout: () => void;
  onClearPinsAutoLayout?: () => void;
  onFitView: () => void;
  onToggleSnapToGrid?: () => void;
  onToggleMiniMap: () => void;
  onToggleInspector: () => void;
  onStartTour?: () => void;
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
  leftPanel, showMiniMap, snapToGrid = false, hasSelection, inspectorOpen = true, hasActiveDoc, canUndo, canRedo, busy,
  theme = "system", onThemeChange,
  onToggleLeftPanel, onAddAnnotation, onUndo, onRedo, onDeleteSelected, onAutoLayout, onClearPinsAutoLayout,
  onFitView, onToggleSnapToGrid, onToggleMiniMap, onToggleInspector, onStartTour
}) => {
  const [annMenuOpen, setAnnMenuOpen] = useState(false);
  const [panelMenuOpen, setPanelMenuOpen] = useState(false);
  const [toolsMenuOpen, setToolsMenuOpen] = useState(false);
  const panelWrapRef = useRef<HTMLDivElement | null>(null);
  const toolsWrapRef = useRef<HTMLDivElement | null>(null);
  const closePanelMenu = useCallback(() => setPanelMenuOpen(false), []);
  const closeToolsMenu = useCallback(() => setToolsMenuOpen(false), []);
  useOutsideClick(panelWrapRef, panelMenuOpen, closePanelMenu, closePanelMenu);
  useOutsideClick(toolsWrapRef, toolsMenuOpen, closeToolsMenu, closeToolsMenu);
  const panelOpen = leftPanel === "catalog" || leftPanel === "outline";
  const closeAllMenus = () => { setPanelMenuOpen(false); setAnnMenuOpen(false); setToolsMenuOpen(false); };

  return (
    <aside
      aria-label="Canvas tool dock"
      data-testid="canvas-tool-dock"
      style={{ transform: "translateY(-50%)" }}
      className="p2a-drawer p2a-sh pointer-events-auto absolute top-1/2 left-3 z-40 flex flex-col items-center gap-1 rounded-2xl border p-1.5 p2a-sub"
    >
      <DockBtn testId="dock-ai" label="AI Architect" title="AI Architect" pressed={leftPanel === "ai"} onClick={() => { closeAllMenus(); onToggleLeftPanel("ai"); }} cls={leftPanel === "ai" ? "border p2a-ind" : "p2a-tind p2a-hind"} Icon={IcoSparkles} />
      <div ref={panelWrapRef} className="relative">
        <DockBtn
          testId="dock-panel"
          label="Panels"
          title="Panels"
          hideTooltip={panelMenuOpen}
          pressed={panelOpen || panelMenuOpen}
          onClick={() => { setAnnMenuOpen(false); setToolsMenuOpen(false); setPanelMenuOpen((v) => !v); }}
          cls={panelOpen || panelMenuOpen ? ACT : HOV}
          Icon={IcoPanel}
        />
        {panelMenuOpen ? (
          <div
            role="menu"
            aria-label="Panels menu"
            data-testid="panel-menu"
            className="p2a-drawer p2a-sh absolute top-0 left-full z-50 ml-3.5 w-52 overflow-hidden rounded-2xl border py-1.5"
          >
            <div className="p2a-bdr p2a-muted border-b px-4 py-2 text-[11px] font-bold tracking-wider uppercase">
              Panels
            </div>
            <div className="py-1">
              {PANEL_ITEMS.map(({ id, label, Icon, iconCls }) => {
                const active = leftPanel === id;
                return (
                  <button
                    key={id}
                    type="button"
                    role="menuitem"
                    data-testid={`panel-menu-${id}`}
                    aria-current={active ? "true" : undefined}
                    onClick={() => { setPanelMenuOpen(false); onToggleLeftPanel(id); }}
                    className={`p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors ${active ? "p2a-bg-a" : ""}`}
                  >
                    <Icon className={`h-4 w-4 shrink-0 ${iconCls}`} />
                    <span className="flex-1">{label}</span>
                    {active ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
                  </button>
                );
              })}
            </div>
          </div>
        ) : null}
      </div>
      {onAddAnnotation ? (
        <div className="relative">
          <DockBtn testId="dock-add-annotation" label="Add Annotation" title="Add Annotation" hideTooltip={annMenuOpen} pressed={annMenuOpen} disabled={!hasActiveDoc || busy} onClick={() => { setPanelMenuOpen(false); setToolsMenuOpen(false); setAnnMenuOpen((v) => !v); }} cls={annMenuOpen ? ACT : HOV} Icon={IcoNote} />
          {annMenuOpen ? (
            <Suspense fallback={null}>
              <AnnotationAddMenu onPick={(k) => { setAnnMenuOpen(false); onAddAnnotation(k); }} onClose={() => setAnnMenuOpen(false)} />
            </Suspense>
          ) : null}
        </div>
      ) : null}
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      <div data-testid="dock-edit-group" className="flex flex-col items-center gap-1">
        <DockBtn label="Undo" title="Undo (Ctrl+Z)" disabled={!canUndo || busy} onClick={onUndo} Icon={IcoUndo} />
        <DockBtn label="Redo" title="Redo (Ctrl+Y)" disabled={!canRedo || busy} onClick={onRedo} Icon={IcoUndo} iconCls="p2a-flip" />
        <DockBtn testId="dock-delete" label="Delete selected element" title="Delete (Del)" disabled={!hasSelection || busy} onClick={onDeleteSelected} cls="p2a-hdng" Icon={IcoTrash} />
      </div>
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      <div data-testid="dock-view-group" className="flex flex-col items-center gap-1">
        {onToggleSnapToGrid ? <DockBtn testId="snap-grid-toggle" label="Toggle Snap-to-Grid" title={snapToGrid ? "Snap Grid: ON" : "Snap Grid: OFF"} pressed={snapToGrid} onClick={onToggleSnapToGrid} cls={snapToGrid ? ACT : HOV} Icon={IcoGrid} /> : null}
        <DockBtn testId="dock-minimap" label="Toggle MiniMap" title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"} pressed={showMiniMap} onClick={onToggleMiniMap} cls={showMiniMap ? "border p2a-btn-accent" : "p2a-twarn p2a-hacc"} Icon={IcoMap} />
      </div>
      <div ref={toolsWrapRef} className="relative">
        <DockBtn
          testId="dock-tools"
          label="Canvas Tools"
          title="Canvas Tools"
          hideTooltip={toolsMenuOpen}
          pressed={toolsMenuOpen || (hasSelection && inspectorOpen)}
          onClick={() => { setPanelMenuOpen(false); setAnnMenuOpen(false); setToolsMenuOpen((v) => !v); }}
          cls={toolsMenuOpen || (hasSelection && inspectorOpen) ? ACT : HOV}
          Icon={IcoSliders}
        />
        {toolsMenuOpen ? (
          <div
            role="menu"
            aria-label="Canvas tools menu"
            data-testid="tools-menu"
            className="p2a-drawer p2a-sh absolute bottom-0 left-full z-50 ml-3.5 w-56 overflow-hidden rounded-2xl border py-1.5"
          >
            <div className="p2a-bdr p2a-muted border-b px-4 py-2 text-[11px] font-bold tracking-wider uppercase">
              Canvas Tools
            </div>
            <div className="py-1">
              <button
                type="button"
                role="menuitem"
                data-testid="dock-auto-layout"
                aria-label="Auto layout architecture"
                disabled={!hasActiveDoc || busy}
                onClick={() => { setToolsMenuOpen(false); onAutoLayout(); }}
                className="p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40"
              >
                <IcoAutoLayout className="p2a-tok h-4 w-4 shrink-0" />
                <span className="flex-1">Auto Layout</span>
              </button>
              {onClearPinsAutoLayout ? (
                <button
                  type="button"
                  role="menuitem"
                  data-testid="clear-pins-btn"
                  aria-label="Clear Pins Only"
                  disabled={!hasActiveDoc || busy}
                  onClick={() => { setToolsMenuOpen(false); onClearPinsAutoLayout(); }}
                  className="p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40"
                >
                  <IcoRefresh className="p2a-sub h-4 w-4 shrink-0" />
                  <span className="flex-1">Clear Pins</span>
                </button>
              ) : null}
              <button
                type="button"
                role="menuitem"
                data-testid="dock-fit-view"
                aria-label="Fit architecture to view"
                disabled={!hasActiveDoc}
                onClick={() => { setToolsMenuOpen(false); onFitView(); }}
                className="p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40"
              >
                <IcoFit className="p2a-sub h-4 w-4 shrink-0" />
                <span className="flex-1">Fit View</span>
                <span className="p2a-muted font-mono text-[11px] font-normal">Ctrl+0</span>
              </button>
            </div>
            <div className="p2a-bdr border-t py-1">
              {onStartTour ? (
                <button
                  type="button"
                  role="menuitem"
                  data-testid="dock-tour-guide"
                  aria-label="Start interactive tour guide"
                  onClick={() => { setToolsMenuOpen(false); onStartTour(); }}
                  className="p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors"
                >
                  <IcoCompass className="p2a-aws h-4 w-4 shrink-0" />
                  <span className="flex-1">Tour Guide</span>
                </button>
              ) : null}
              <button
                type="button"
                role="menuitem"
                data-testid="dock-inspector"
                aria-label="Toggle Properties Inspector"
                aria-current={hasSelection && inspectorOpen ? "true" : undefined}
                disabled={!hasSelection}
                onClick={() => { setToolsMenuOpen(false); onToggleInspector(); }}
                className={`p2a-hov p2a-txt flex w-full items-center gap-3 px-4 py-2.5 text-left text-[13px] font-semibold transition-colors disabled:cursor-not-allowed disabled:opacity-40 ${hasSelection && inspectorOpen ? "p2a-bg-a" : ""}`}
              >
                <IcoSliders className="p2a-tind h-4 w-4 shrink-0" />
                <span className="flex-1">Properties</span>
                {hasSelection && inspectorOpen ? <span className="h-1.5 w-1.5 rounded-full bg-amber-400" /> : null}
              </button>
            </div>
            {onThemeChange ? (
              <div className="p2a-bdr border-t px-3 pt-2 pb-2">
                <div className="p2a-sec-hdr mb-1.5 px-1">Appearance</div>
                <div role="radiogroup" aria-label="Canvas theme" className="p2a-bg-ch grid grid-cols-3 gap-1 rounded-xl p-1">
                  {THEME_OPTIONS.map(({ id, label, Icon }) => (
                    <button
                      key={id}
                      type="button"
                      role="radio"
                      aria-checked={theme === id}
                      onClick={() => onThemeChange(id)}
                      className={`p2a-tr flex flex-col items-center justify-center gap-0.5 rounded-lg py-1.5 p2a-sm font-medium ${
                        theme === id ? "p2a-navy" : "p2a-sub p2a-hov p2a-htxt"
                      }`}
                    >
                      <Icon className="h-3.5 w-3.5" />
                      <span>{label}</span>
                    </button>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
        ) : null}
      </div>
    </aside>
  );
};
