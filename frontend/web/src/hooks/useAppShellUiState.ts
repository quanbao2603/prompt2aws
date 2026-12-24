import { useCallback, useEffect, useState } from "react";

import type { ArchitectureDocument } from "../api/types";
import type { AppUpdateCheckDto } from "../api/services/systemUpdateApi";
import type {
  CanvasMinistackNodeBadge,
  CanvasPlaybackOverlayState,
  CollabCanvasBridge,
  MiniStackConsoleTarget,
  NodeDisplayMode,
  SelectedElement,
  TourRevealTarget
} from "../canvas/canvasStateTypes";

export function locateElementInDocument(
  document: ArchitectureDocument | null,
  elementId: string
): { pageId: string; selected: SelectedElement } | null {
  if (!document || !elementId) return null;
  for (const page of document.pages) {
    if (page.topology.nodes.some((n) => n.id === elementId)) {
      return { pageId: page.id, selected: { type: "node", id: elementId } };
    }
    if (page.topology.containers.some((c) => c.id === elementId)) {
      return { pageId: page.id, selected: { type: "container", id: elementId } };
    }
  }
  return null;
}

export interface AppShellUiStateParams {
  activeDocId: string;
  activeTab: string;
  tourOpen: boolean;
}

export function useAppShellUiState({ activeDocId, activeTab, tourOpen }: AppShellUiStateParams) {
  const [quickSearchOpen, setQuickSearchOpen] = useState(false);
  const [shortcutsOpen, setShortcutsOpen] = useState(false);
  const [mcpTokenOpen, setMcpTokenOpen] = useState(false);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<AppUpdateCheckDto | null>(null);
  const [updateBannerDismissed, setUpdateBannerDismissed] = useState(false);
  const [aiModelsOpen, setAiModelsOpen] = useState(false);
  const [awsImportOpen, setAwsImportOpen] = useState(false);
  const [specModalOpen, setSpecModalOpen] = useState(false);
  const [mermaidModalOpen, setMermaidModalOpen] = useState(false);
  const [nodeDisplayMode, setNodeDisplayMode] = useState<NodeDisplayMode>("icon");
  const [animateEdges, setAnimateEdges] = useState(false);
  const [playbackOpen, setPlaybackOpen] = useState(false);
  const [playbackOverlay, setPlaybackOverlay] = useState<CanvasPlaybackOverlayState | null>(null);
  const [ministackOpen, setMinistackOpen] = useState(false);
  const [ministackEndpoint, setMinistackEndpoint] = useState("http://127.0.0.1:4566");
  const [ministackRegion, setMinistackRegion] = useState("us-east-1");
  const [ministackBadges, setMinistackBadges] = useState<ReadonlyMap<string, CanvasMinistackNodeBadge> | null>(null);
  const [ministackConsoleTarget, setMinistackConsoleTarget] = useState<MiniStackConsoleTarget | null>(null);
  const [laserActive, setLaserActive] = useState(false);
  const [tourReveal, setTourReveal] = useState<TourRevealTarget>(null);
  const [collabOpen, setCollabOpen] = useState(false);
  const [collabMounted, setCollabMounted] = useState(false);
  const [collabBridge, setCollabBridge] = useState<CollabCanvasBridge>({ connected: false, remoteCursors: [] });

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setQuickSearchOpen((v) => !v);
        return;
      }
      const t = e.target as HTMLElement | null;
      const inField = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
      if (!inField && !e.ctrlKey && !e.metaKey && !e.altKey && e.key === "?") {
        e.preventDefault();
        setShortcutsOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  useEffect(() => {
    setMinistackBadges(null);
    setMinistackConsoleTarget(null);
  }, [activeDocId]);

  useEffect(() => {
    const onLaserKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && laserActive) {
        setLaserActive(false);
        return;
      }
      if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
      if (e.key.toLowerCase() !== "l") return;
      const t = e.target as HTMLElement | null;
      const inField = t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName));
      if (inField || activeTab !== "canvas") return;
      if (quickSearchOpen || shortcutsOpen || mcpTokenOpen || aiModelsOpen || awsImportOpen || tourOpen) return;
      e.preventDefault();
      setLaserActive((v) => !v);
    };
    window.addEventListener("keydown", onLaserKey);
    return () => window.removeEventListener("keydown", onLaserKey);
  }, [activeTab, laserActive, quickSearchOpen, shortcutsOpen, mcpTokenOpen, aiModelsOpen, awsImportOpen, tourOpen]);

  const collapseCanvasOverlays = useCallback(() => {
    setLaserActive(false);
    setCollabOpen(false);
    setPlaybackOpen(false);
    setPlaybackOverlay(null);
    setMinistackOpen(false);
    setMinistackConsoleTarget(null);
  }, []);

  const resetForGoHome = useCallback(() => {
    setQuickSearchOpen(false);
    setShortcutsOpen(false);
    setTourReveal(null);
    setAiModelsOpen(false);
    setAwsImportOpen(false);
    setPlaybackOpen(false);
    setPlaybackOverlay(null);
    setMinistackOpen(false);
    setMinistackConsoleTarget(null);
    setLaserActive(false);
  }, []);

  const openMinistackConsoleForNode = useCallback(
    (nodeId: string, activeDoc: ArchitectureDocument | null, activePageId: string) => {
      const badge = ministackBadges?.get(nodeId);
      if (!badge || !badge.serviceKind) {
        setMinistackOpen(true);
        return;
      }
      const page = activeDoc?.pages.find((p) => p.id === activePageId) ?? activeDoc?.pages[0];
      const node = page?.topology.nodes.find((n) => n.id === nodeId);
      setMinistackConsoleTarget({
        nodeId,
        label: node?.label ?? nodeId,
        serviceKind: badge.serviceKind as MiniStackConsoleTarget["serviceKind"],
        resourceName: badge.resourceName
      });
    },
    [ministackBadges]
  );

  return {
    quickSearchOpen, setQuickSearchOpen,
    shortcutsOpen, setShortcutsOpen,
    mcpTokenOpen, setMcpTokenOpen,
    updateModalOpen, setUpdateModalOpen,
    updateStatus, setUpdateStatus,
    updateBannerDismissed, setUpdateBannerDismissed,
    aiModelsOpen, setAiModelsOpen,
    awsImportOpen, setAwsImportOpen,
    specModalOpen, setSpecModalOpen,
    mermaidModalOpen, setMermaidModalOpen,
    nodeDisplayMode, setNodeDisplayMode,
    animateEdges, setAnimateEdges,
    playbackOpen, setPlaybackOpen,
    playbackOverlay, setPlaybackOverlay,
    ministackOpen, setMinistackOpen,
    ministackEndpoint, setMinistackEndpoint,
    ministackRegion, setMinistackRegion,
    ministackBadges, setMinistackBadges,
    ministackConsoleTarget, setMinistackConsoleTarget,
    laserActive, setLaserActive,
    tourReveal, setTourReveal,
    collabOpen, setCollabOpen,
    collabMounted, setCollabMounted,
    collabBridge, setCollabBridge,
    collapseCanvasOverlays,
    resetForGoHome,
    openMinistackConsoleForNode
  };
}
