/**
 * React contexts scoped to the interactive ArchitectureCanvas subtree.
 */

import { createContext } from "react";

import type { IconLoaderPort } from "../../api/client";
import type { CatalogServiceMetadata, ResolvedTheme, ThemePreset } from "../../api/types";
import type { QuickConnectDirection } from "../../canvas/layoutAdapter";

export interface CanvasThemeState {
  theme: ThemePreset;
  resolvedTheme: ResolvedTheme;
}

export const CanvasIconContext = createContext<IconLoaderPort | null>(null);
export const CanvasThemeContext = createContext<CanvasThemeState>({
  theme: "system",
  resolvedTheme: "dark"
});
export const CanvasResizeContext = createContext<
  ((id: string, x: number, y: number, w: number, h: number) => void) | null
>(null);
export const CanvasQuickConnectContext = createContext<{
  activeNodeId: string | null;
  openPicker: (sourceNodeId: string, direction: QuickConnectDirection, anchorRect: DOMRect) => void;
} | null>(null);
export const CanvasServiceMetadataContext = createContext<
  ReadonlyMap<string, CatalogServiceMetadata> | null
>(null);
