import React from "react";
import {
  Layers,
  LayoutGrid,
  Map as MapIcon,
  Maximize2,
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
  onFitView: () => void;
  onToggleMiniMap: () => void;
  onToggleInspector: () => void;
}

const dockBtnBase =
  "flex h-9 w-9 items-center justify-center rounded-xl transition focus-visible:outline-2 focus-visible:outline-[#FF9900] disabled:cursor-not-allowed disabled:opacity-35";

const hoverNeutral = "hover:bg-[var(--p2a-surface-hover)] hover:text-[var(--p2a-text)]";
const activeNeutral =
  "bg-[var(--p2a-surface-active)] text-[var(--p2a-text)] ring-1 ring-[var(--p2a-border-strong)]";

export const CanvasToolDock: React.FC<CanvasToolDockProps> = ({
  leftPanel,
  showMiniMap,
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
  onFitView,
  onToggleMiniMap,
  onToggleInspector
}) => (
  <aside
    aria-label="Canvas tool dock"
    data-testid="canvas-tool-dock"
    className="p2a-drawer pointer-events-auto absolute top-1/2 left-3 z-30 flex -translate-y-1/2 flex-col items-center gap-1 rounded-2xl border p-1.5 text-[var(--p2a-text-secondary)] shadow-2xl backdrop-blur-md"
  >
    <button
      type="button"
      data-testid="dock-ai"
      aria-label="AI Architect"
      aria-pressed={leftPanel === "ai"}
      title="AI Architect & Models (Preview -> Approve)"
      onClick={() => onToggleLeftPanel("ai")}
      className={`${dockBtnBase} ${
        leftPanel === "ai"
          ? "bg-[var(--p2a-indigo-bg)] text-[var(--p2a-indigo-text)] ring-1 ring-[var(--p2a-indigo-border)]"
          : "text-[var(--p2a-indigo-text)] hover:bg-[var(--p2a-indigo-bg)]"
      }`}
    >
      <Sparkles className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      data-testid="dock-catalog"
      aria-label="AWS Catalog"
      aria-pressed={leftPanel === "catalog"}
      title="AWS Catalog (810 icons & Groups)"
      onClick={() => onToggleLeftPanel("catalog")}
      className={`${dockBtnBase} ${leftPanel === "catalog" ? activeNeutral : hoverNeutral}`}
    >
      <LayoutGrid className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      data-testid="dock-outline"
      aria-label="Outline Layers"
      aria-pressed={leftPanel === "outline"}
      title="Architecture Outline (Containers & Services)"
      onClick={() => onToggleLeftPanel("outline")}
      className={`${dockBtnBase} ${leftPanel === "outline" ? activeNeutral : hoverNeutral}`}
    >
      <Layers className="h-[18px] w-[18px]" />
    </button>

    <div className="my-0.5 h-px w-6 bg-[var(--p2a-border)]" />

    <button
      type="button"
      aria-label="Undo"
      title="Undo (Ctrl+Z)"
      disabled={!canUndo || busy}
      onClick={onUndo}
      className={`${dockBtnBase} ${hoverNeutral}`}
    >
      <Undo2 className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      aria-label="Redo"
      title="Redo (Ctrl+Shift+Z)"
      disabled={!canRedo || busy}
      onClick={onRedo}
      className={`${dockBtnBase} ${hoverNeutral}`}
    >
      <Redo2 className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      data-testid="dock-delete"
      aria-label="Delete selected element"
      title="Delete selected (Del / Backspace)"
      disabled={!hasSelection || busy}
      onClick={onDeleteSelected}
      className={`${dockBtnBase} hover:bg-[var(--p2a-danger-bg)] hover:text-[var(--p2a-danger-text)]`}
    >
      <Trash2 className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      data-testid="dock-auto-layout"
      aria-label="Auto layout architecture"
      title="Auto Layout — Standardize & organize diagram cleanly"
      disabled={!hasActiveDoc || busy}
      onClick={onAutoLayout}
      className={`${dockBtnBase} text-[var(--p2a-success-text)] hover:bg-[var(--p2a-success-bg)]`}
    >
      <Wand2 className="h-[17px] w-[17px]" />
    </button>

    <button
      type="button"
      aria-label="Fit architecture to view"
      title="Fit View (Ctrl+0)"
      disabled={!hasActiveDoc}
      onClick={onFitView}
      className={`${dockBtnBase} ${hoverNeutral}`}
    >
      <Maximize2 className="h-[17px] w-[17px]" />
    </button>

    <div className="my-0.5 h-px w-6 bg-[var(--p2a-border)]" />

    <button
      type="button"
      data-testid="dock-minimap"
      aria-label="Toggle MiniMap"
      aria-pressed={showMiniMap}
      title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"}
      onClick={onToggleMiniMap}
      className={`${dockBtnBase} ${
        showMiniMap
          ? "bg-[var(--p2a-accent-bg)] text-[var(--p2a-accent-text)] ring-1 ring-[var(--p2a-accent-border)]"
          : "text-[var(--p2a-accent-text)] hover:bg-[var(--p2a-accent-bg)]"
      }`}
    >
      <MapIcon className="h-[18px] w-[18px]" />
    </button>

    <button
      type="button"
      data-testid="dock-inspector"
      aria-label="Toggle Properties Inspector"
      aria-pressed={hasSelection}
      title={
        hasSelection
          ? "Close Properties Inspector"
          : "Select an element to inspect properties"
      }
      disabled={!hasSelection}
      onClick={onToggleInspector}
      className={`${dockBtnBase} ${hasSelection ? activeNeutral : hoverNeutral}`}
    >
      <SlidersHorizontal className="h-[18px] w-[18px]" />
    </button>
  </aside>
);
