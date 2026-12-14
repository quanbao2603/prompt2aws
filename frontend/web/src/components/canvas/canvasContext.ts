/**
 * React contexts scoped to the interactive ArchitectureCanvas subtree.
 */

import { createContext } from "react";

import type { IconLoaderPort } from "../../api/client";
import type { CatalogServiceMetadata, ResolvedTheme, ThemePreset } from "../../api/types";
import type { QuickConnectDirection } from "../../canvas/pinPatchBuilder";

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

export const CanvasIconContext = createContext<IconLoaderPort | null>(null);
export const CanvasThemeContext = createContext<CanvasThemeState>({
  theme: "system",
  resolvedTheme: "dark"
});
export const CanvasResizeContext = createContext<
  ((id: string, x: number, y: number, w: number, h: number) => void) | null
>(null);
export const CanvasAnnotationResizeContext = createContext<
  ((id: string, x: number, y: number, w: number, h: number) => void) | null
>(null);
export const CanvasQuickConnectContext = createContext<{
  activeNodeId: string | null;
  openPicker: (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => void;
} | null>(null);
export interface CanvasInlineRenameState {
  busy: boolean;
  disabled: boolean;
  onRenameNode: (id: string, label: string) => void;
  onRenameContainer: (id: string, label: string) => void;
  onRenameEdge: (id: string, label: string) => void;
  onUpdateAnnotationText?: (id: string, text: string) => void;
}

export const CanvasServiceMetadataContext = createContext<
  ReadonlyMap<string, CatalogServiceMetadata> | null
>(null);
export const CanvasInlineRenameContext = createContext<CanvasInlineRenameState | null>(null);
export const CanvasEdgeSelectContext = createContext<((edgeId: string) => void) | null>(null);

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
