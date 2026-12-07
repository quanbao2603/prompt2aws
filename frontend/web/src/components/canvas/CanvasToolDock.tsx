import React from "react";
import {
  Grid3X3,
  Layers,
  LayoutGrid,
  Map as MapIcon,
  Maximize2,
  PinOff,
  Redo2,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  Undo2,
  Wand2
} from "lucide-react";

export type LeftDockPanel = "ai" | "catalog" | "outline" | null;

interface CanvasToolDockProps {
  leftPanel: LeftDockPanel;
  showMiniMap: boolean;
  snapToGrid?: boolean;
  hasSelection: boolean;
  hasActiveDoc: boolean;
  canUndo: boolean;
  canRedo: boolean;
  busy: boolean;
  onToggleLeftPanel: (panel: "ai" | "catalog" | "outline") => void;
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

const dockBtnBase =
  "flex h-9 w-9 items-center justify-center rounded-xl transition focus-visible:outline-2 focus-visible:outline-[#FF9900] disabled:cursor-not-allowed disabled:opacity-35";

const hoverNeutral = "hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]";
const activeNeutral =
  "bg-[var(--p2a-surface-active)] text-[var(--p2a-text)] ring-1 ring-[var(--p2a-border-strong)]";

const DockBtn: React.FC<{
  testId?: string;
  label: string;
  title: string;
  pressed?: boolean;
  disabled?: boolean;
  cls?: string;
  onClick: () => void;
  children: React.ReactNode;
}> = ({ testId, label, title, pressed, disabled, cls, onClick, children }) => (
  <button
    type="button"
    data-testid={testId}
    aria-label={label}
    aria-pressed={pressed}
    title={title}
    disabled={disabled}
    onClick={onClick}
    className={`${dockBtnBase} ${cls ?? hoverNeutral}`}
  >
    {children}
  </button>
);

export const CanvasToolDock: React.FC<CanvasToolDockProps> = ({
  leftPanel,
  showMiniMap,
  snapToGrid = false,
  hasSelection,
  hasActiveDoc,
  canUndo,
  canRedo,
  busy,
  onToggleLeftPanel,
  onUndo,
  onRedo,
  onDeleteSelected,
  onAutoLayout,
  onClearPinsAutoLayout,
  onFitView,
  onToggleSnapToGrid,
  onToggleMiniMap,
  onToggleInspector
}) => (
  <aside
    aria-label="Canvas tool dock"
    data-testid="canvas-tool-dock"
    className="p2a-drawer pointer-events-auto absolute top-1/2 left-3 z-30 flex -translate-y-1/2 flex-col items-center gap-1 rounded-2xl border p-1.5 text-[var(--p2a-text-secondary)] shadow-2xl backdrop-blur-md"
  >
    <DockBtn
      testId="dock-ai"
      label="AI Architect"
      title="AI Architect & Models (Preview -> Approve)"
      pressed={leftPanel === "ai"}
      onClick={() => onToggleLeftPanel("ai")}
      cls={
        leftPanel === "ai"
          ? "bg-[var(--p2a-indigo-bg)] text-[var(--p2a-indigo-text)] ring-1 ring-[var(--p2a-indigo-border)]"
          : "text-[var(--p2a-indigo-text)] hover:bg-[var(--p2a-indigo-bg)]"
      }
    >
      <Sparkles className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn
      testId="dock-catalog"
      label="AWS Catalog"
      title="AWS Catalog (810 icons & Groups)"
      pressed={leftPanel === "catalog"}
      onClick={() => onToggleLeftPanel("catalog")}
      cls={leftPanel === "catalog" ? activeNeutral : hoverNeutral}
    >
      <LayoutGrid className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn
      testId="dock-outline"
      label="Outline Layers"
      title="Architecture Outline (Containers & Services)"
      pressed={leftPanel === "outline"}
      onClick={() => onToggleLeftPanel("outline")}
      cls={leftPanel === "outline" ? activeNeutral : hoverNeutral}
    >
      <Layers className="h-[18px] w-[18px]" />
    </DockBtn>

    <div className="my-0.5 h-px w-6 bg-[var(--p2a-border)]" />

    <DockBtn label="Undo" title="Undo (Ctrl+Z)" disabled={!canUndo || busy} onClick={onUndo}>
      <Undo2 className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn label="Redo" title="Redo (Ctrl+Shift+Z)" disabled={!canRedo || busy} onClick={onRedo}>
      <Redo2 className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn
      testId="dock-delete"
      label="Delete selected element"
      title="Delete selected (Del / Backspace)"
      disabled={!hasSelection || busy}
      onClick={onDeleteSelected}
      cls="hover:bg-[var(--p2a-danger-bg)] hover:text-[var(--p2a-danger-text)]"
    >
      <Trash2 className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn
      testId="dock-auto-layout"
      label="Auto layout architecture"
      title="Adopt Visual Containment + Auto-Layout"
      disabled={!hasActiveDoc || busy}
      onClick={onAutoLayout}
      cls="text-[var(--p2a-success-text)] hover:bg-[var(--p2a-success-bg)]"
    >
      <Wand2 className="h-[17px] w-[17px]" />
    </DockBtn>
    {onClearPinsAutoLayout ? (
      <DockBtn
        testId="clear-pins-btn"
        label="Clear Pins Only"
        title="Clear Pins Only — Auto-layout without reparenting"
        disabled={!hasActiveDoc || busy}
        onClick={onClearPinsAutoLayout}
      >
        <PinOff className="h-[17px] w-[17px]" />
      </DockBtn>
    ) : null}
    <DockBtn
      label="Fit architecture to view"
      title="Fit View (Ctrl+0)"
      disabled={!hasActiveDoc}
      onClick={onFitView}
    >
      <Maximize2 className="h-[17px] w-[17px]" />
    </DockBtn>

    <div className="my-0.5 h-px w-6 bg-[var(--p2a-border)]" />

    {onToggleSnapToGrid ? (
      <DockBtn
        testId="snap-grid-toggle"
        label="Toggle Snap-to-Grid"
        title={snapToGrid ? "Snap-to-Grid: ON (20px)" : "Snap-to-Grid: OFF (20px)"}
        pressed={snapToGrid}
        onClick={onToggleSnapToGrid}
        cls={snapToGrid ? activeNeutral : hoverNeutral}
      >
        <Grid3X3 className="h-[17px] w-[17px]" />
      </DockBtn>
    ) : null}

    <DockBtn
      testId="dock-minimap"
      label="Toggle MiniMap"
      title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"}
      pressed={showMiniMap}
      onClick={onToggleMiniMap}
      cls={
        showMiniMap
          ? "bg-[var(--p2a-accent-bg)] text-[var(--p2a-accent-text)] ring-1 ring-[var(--p2a-accent-border)]"
          : "text-[var(--p2a-accent-text)] hover:bg-[var(--p2a-accent-bg)]"
      }
    >
      <MapIcon className="h-[18px] w-[18px]" />
    </DockBtn>
    <DockBtn
      testId="dock-inspector"
      label="Toggle Properties Inspector"
      title={hasSelection ? "Close Properties Inspector" : "Select an element to inspect properties"}
      pressed={hasSelection}
      disabled={!hasSelection}
      onClick={onToggleInspector}
      cls={hasSelection ? activeNeutral : hoverNeutral}
    >
      <SlidersHorizontal className="h-[18px] w-[18px]" />
    </DockBtn>
  </aside>
);
