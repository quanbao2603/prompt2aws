/**
 * Consolidated React contexts (`CanvasInteractionContext` and `CanvasSelectionContext`)
 * scoped to the interactive `ArchitectureCanvas` subtree (`S4-4`).
 */

import { createContext } from "react";

import type { IconLoaderPort } from "../../api/client";
import type { CatalogServiceMetadata, IntPoint, ResolvedTheme, ThemePreset } from "../../api/types";
import type { QuickConnectDirection } from "../../canvas/pinPatchBuilder";
import type { SelectedElement } from "../../hooks/useCanvasMutations";

export interface CanvasThemeState {
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
}

export const PREVIEW_BADGE_BG: Record<string, string> = {
  added: "bg-emerald-500",
  updated: "bg-amber-500",
  deleted: "bg-red-600"
};

export const PREVIEW_BADGE_LABEL: Record<string, string> = {
  added: "+ NEW",
  updated: "MOD",
  deleted: "DEL"
};

export const PREVIEW_RING: Record<string, string> = {
  added: "p2a-ring outline-emerald-500",
  updated: "p2a-ring outline-amber-500",
  deleted: "p2a-del-ring"
};

export interface CanvasInlineRenameState {
  busy: boolean;
  disabled: boolean;
  onRenameNode: (id: string, label: string) => void;
  onRenameContainer: (id: string, label: string) => void;
  onRenameEdge: (id: string, label: string) => void;
  onUpdateAnnotationText?: (id: string, text: string) => void;
}

export interface CanvasInteractionState {
  iconLoader: IconLoaderPort | null;
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
  serviceMetadataIndex: ReadonlyMap<string, CatalogServiceMetadata> | null;
  onResizeContainer: ((id: string, x: number, y: number, w: number, h: number) => void) | null;
  onResizeAnnotation: ((id: string, x: number, y: number, w: number, h: number) => void) | null;
  inlineRename: CanvasInlineRenameState | null;
  onSetEdgeWaypoints: ((edgeId: string, waypoints: IntPoint[]) => void) | null;
  openQuickConnectPicker:
    | ((sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => void)
    | null;
}

export const DEFAULT_CANVAS_INTERACTION: CanvasInteractionState = {
  iconLoader: null,
  theme: "system",
  resolvedTheme: "dark",
  serviceMetadataIndex: null,
  onResizeContainer: null,
  onResizeAnnotation: null,
  inlineRename: null,
  onSetEdgeWaypoints: null,
  openQuickConnectPicker: null
};

export interface CanvasSelectionState {
  selectedId: string | null;
  activeQuickConnectNodeId: string | null;
  onSelect: ((sel: SelectedElement | null) => void) | null;
  onSelectEdge: ((edgeId: string) => void) | null;
}

export const DEFAULT_CANVAS_SELECTION: CanvasSelectionState = {
  selectedId: null,
  activeQuickConnectNodeId: null,
  onSelect: null,
  onSelectEdge: null
};

export const CanvasInteractionContext = createContext<CanvasInteractionState>(DEFAULT_CANVAS_INTERACTION);
export const CanvasSelectionContext = createContext<CanvasSelectionState>(DEFAULT_CANVAS_SELECTION);

export function memoPropsEqual(
  prev: { id: string; selected?: boolean; data?: unknown },
  next: { id: string; selected?: boolean; data?: unknown }
): boolean {
  if (prev.id !== next.id || prev.selected !== next.selected) return false;
  if (prev.data === next.data) return true;
  const a = (prev.data ?? {}) as Record<string, unknown>;
  const b = (next.data ?? {}) as Record<string, unknown>;
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  for (const k of keys) if (!Object.is(a[k], b[k])) return false;
  return true;
}
