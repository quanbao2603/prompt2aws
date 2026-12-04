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
  theme: "light" | "dark" | "system";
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

export const CanvasToolDock: React.FC<CanvasToolDockProps> = ({
  theme,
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
}) => {
  const isLight = theme === "light";
  const dockShell = isLight
    ? "border-slate-200/95 bg-white/95 text-slate-600 shadow-lg"
    : "border-slate-700/80 bg-[#0d182d]/95 text-slate-300 shadow-2xl";
  const dividerClass = isLight ? "bg-slate-200" : "bg-slate-700/80";
  const hoverNeutral = isLight ? "hover:bg-slate-100 hover:text-slate-900" : "hover:bg-slate-800 hover:text-white";
  const activeNeutral = isLight
    ? "bg-slate-200/90 text-slate-900 ring-1 ring-slate-300"
    : "bg-slate-700/90 text-white ring-1 ring-slate-500/70";

  return (
    <aside
      aria-label="Canvas tool dock"
      data-testid="canvas-tool-dock"
      className={`pointer-events-auto absolute top-1/2 left-3 z-30 flex -translate-y-1/2 flex-col items-center gap-1 rounded-2xl border p-1.5 backdrop-blur-md ${dockShell}`}
    >
      {/* Group 1: Floating Left Panel Toggles (AI Architect, AWS Catalog, Outline) */}
      <button
        type="button"
        data-testid="dock-ai"
        aria-label="AI Architect"
        aria-pressed={leftPanel === "ai"}
        title="AI Architect & Models (Preview -> Approve)"
        onClick={() => onToggleLeftPanel("ai")}
        className={`${dockBtnBase} ${
          leftPanel === "ai"
            ? isLight
              ? "bg-indigo-100 text-indigo-700 ring-1 ring-indigo-300"
              : "bg-indigo-500/25 text-indigo-300 ring-1 ring-indigo-400/50"
            : isLight
              ? "text-indigo-600 hover:bg-indigo-50 hover:text-indigo-700"
              : "text-indigo-400 hover:bg-slate-800 hover:text-indigo-300"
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

      <div className={`my-0.5 h-px w-6 ${dividerClass}`} />

      {/* Group 2: Canvas Edit & Viewport Actions */}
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
        className={`${dockBtnBase} ${
          isLight ? "hover:bg-red-50 hover:text-red-600" : "hover:bg-red-500/20 hover:text-red-300"
        }`}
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
        className={`${dockBtnBase} ${
          isLight
            ? "text-emerald-600 hover:bg-emerald-50 hover:text-emerald-700"
            : "text-emerald-400 hover:bg-emerald-500/20 hover:text-emerald-300"
        }`}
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

      <div className={`my-0.5 h-px w-6 ${dividerClass}`} />

      {/* Group 3: Canvas Utilities (MiniMap, Inspector) */}
      <button
        type="button"
        data-testid="dock-minimap"
        aria-label="Toggle MiniMap"
        aria-pressed={showMiniMap}
        title={showMiniMap ? "Hide MiniMap" : "Show MiniMap"}
        onClick={onToggleMiniMap}
        className={`${dockBtnBase} ${
          showMiniMap
            ? isLight
              ? "bg-amber-100 text-amber-700 ring-1 ring-amber-300"
              : "bg-amber-500/20 text-amber-300 ring-1 ring-amber-400/50"
            : isLight
              ? "text-amber-600 hover:bg-amber-50 hover:text-amber-700"
              : "text-amber-400 hover:bg-slate-800 hover:text-amber-300"
        }`}
      >
        <MapIcon className="h-[18px] w-[18px]" />
      </button>

      <button
        type="button"
        data-testid="dock-inspector"
        aria-label="Toggle Properties Inspector"
        aria-pressed={hasSelection}
        title={hasSelection ? "Close Properties Inspector" : "Select an element to inspect properties"}
        disabled={!hasSelection}
        onClick={onToggleInspector}
        className={`${dockBtnBase} ${hasSelection ? activeNeutral : hoverNeutral}`}
      >
        <SlidersHorizontal className="h-[18px] w-[18px]" />
      </button>
    </aside>
  );
};
