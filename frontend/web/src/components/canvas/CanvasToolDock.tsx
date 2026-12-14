import React, { Suspense, lazy, useState } from "react";

import type { AnnotationKind } from "../../api/types";
import { IcoAutoLayout, IcoFit, IcoGrid, IcoLayers, IcoMap, IcoNote, IcoRefresh, IcoServer, IcoSliders, IcoSparkles, IcoTrash, IcoUndo } from "../SvgIcon";

const AnnotationAddMenu = lazy(() => import("./AnnotationAddMenu"));

export type LeftDockPanel = "ai" | "catalog" | "outline" | null;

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
}

const HOV = "p2a-hov p2a-htxt";
const ACT = "p2a-act p2a-bg-a p2a-txt";

const DockBtn: React.FC<{
  testId?: string;
  label: string;
  title?: string;
  pressed?: boolean;
  disabled?: boolean;
  cls?: string;
  iconCls?: string;
  onClick: () => void;
  Icon: React.FC<{ className?: string }>;
}> = ({ testId, label, title = label, pressed, disabled, cls = HOV, iconCls = "", onClick, Icon }) => (
  <button type="button" data-testid={testId} aria-label={label} aria-pressed={pressed} title={title} disabled={disabled} onClick={onClick} className={`p2a-dock-btn ${cls}`}>
    <Icon className={`h-4 w-4 ${iconCls}`} />
  </button>
);

export const CanvasToolDock: React.FC<CanvasToolDockProps> = ({
  leftPanel, showMiniMap, snapToGrid = false, hasSelection, inspectorOpen = true, hasActiveDoc, canUndo, canRedo, busy,
  onToggleLeftPanel, onAddAnnotation, onUndo, onRedo, onDeleteSelected, onAutoLayout, onClearPinsAutoLayout,
  onFitView, onToggleSnapToGrid, onToggleMiniMap, onToggleInspector
}) => {
  const [annMenuOpen, setAnnMenuOpen] = useState(false);

  return (
    <aside
      aria-label="Canvas tool dock"
      data-testid="canvas-tool-dock"
      style={{ transform: "translateY(-50%)" }}
      className="p2a-drawer p2a-sh pointer-events-auto absolute top-1/2 left-3 z-30 flex flex-col items-center gap-1 rounded-xl border p-1.5 p2a-sub"
    >
      <DockBtn testId="dock-ai" label="AI Architect" title="AI Architect & Models" pressed={leftPanel === "ai"} onClick={() => onToggleLeftPanel("ai")} cls={leftPanel === "ai" ? "border p2a-ind" : "p2a-tind p2a-hind"} Icon={IcoSparkles} />
      <DockBtn testId="dock-catalog" label="AWS Catalog" pressed={leftPanel === "catalog"} onClick={() => onToggleLeftPanel("catalog")} cls={leftPanel === "catalog" ? ACT : HOV} Icon={IcoServer} />
      <DockBtn testId="dock-outline" label="Outline Layers" title="Architecture Outline" pressed={leftPanel === "outline"} onClick={() => onToggleLeftPanel("outline")} cls={leftPanel === "outline" ? ACT : HOV} Icon={IcoLayers} />
      {onAddAnnotation ? (
        <div className="relative">
          <DockBtn testId="dock-add-annotation" label="Add Annotation" title="Add Note / Callout / Legend" pressed={annMenuOpen} disabled={!hasActiveDoc || busy} onClick={() => setAnnMenuOpen((v) => !v)} cls={annMenuOpen ? ACT : HOV} Icon={IcoNote} />
          {annMenuOpen ? (
            <Suspense fallback={null}>
              <AnnotationAddMenu onPick={(k) => { setAnnMenuOpen(false); onAddAnnotation(k); }} onClose={() => setAnnMenuOpen(false)} />
            </Suspense>
          ) : null}
        </div>
      ) : null}
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      <DockBtn label="Undo" title="Undo (Ctrl+Z)" disabled={!canUndo || busy} onClick={onUndo} Icon={IcoUndo} />
      <DockBtn label="Redo" title="Redo (Ctrl+Shift+Z)" disabled={!canRedo || busy} onClick={onRedo} Icon={IcoUndo} iconCls="p2a-flip" />
      <DockBtn testId="dock-delete" label="Delete selected element" title="Delete selected" disabled={!hasSelection || busy} onClick={onDeleteSelected} cls="p2a-hdng" Icon={IcoTrash} />
      <DockBtn testId="dock-auto-layout" label="Auto layout architecture" title="Auto-Layout + Containment" disabled={!hasActiveDoc || busy} onClick={onAutoLayout} cls="p2a-tok p2a-hsuc" Icon={IcoAutoLayout} />
      {onClearPinsAutoLayout ? <DockBtn testId="clear-pins-btn" label="Clear Pins Only" disabled={!hasActiveDoc || busy} onClick={onClearPinsAutoLayout} Icon={IcoRefresh} /> : null}
      <DockBtn label="Fit architecture to view" title="Fit View (Ctrl+0)" disabled={!hasActiveDoc} onClick={onFitView} Icon={IcoFit} />
      <div className="my-0.5 h-px w-6 p2a-bg-b" />
      {onToggleSnapToGrid ? <DockBtn testId="snap-grid-toggle" label="Toggle Snap-to-Grid" title={snapToGrid ? "Snap-to-Grid: ON" : "Snap-to-Grid: OFF"} pressed={snapToGrid} onClick={onToggleSnapToGrid} cls={snapToGrid ? ACT : HOV} Icon={IcoGrid} /> : null}
      <DockBtn testId="dock-minimap" label="Toggle MiniMap" title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"} pressed={showMiniMap} onClick={onToggleMiniMap} cls={showMiniMap ? "border p2a-btn-accent" : "p2a-twarn p2a-hacc"} Icon={IcoMap} />
      <DockBtn testId="dock-inspector" label="Toggle Properties Inspector" pressed={hasSelection && inspectorOpen} disabled={!hasSelection} onClick={onToggleInspector} cls={hasSelection && inspectorOpen ? ACT : HOV} Icon={IcoSliders} />
    </aside>
  );
};
