/**
 * Keyboard shortcuts, Space+Drag / Ctrl+Drag pan, Arrow nudge debounce, and zoom helpers
 * for `CanvasViewport` (`W-P1-1`, `W-P1-2`).
 */

import { useEffect, useRef, useState } from "react";
import type { Node as RfNode, Viewport } from "@xyflow/react";

import type { PinElementTarget } from "../../canvas/patches/pinPatchBuilder";
import { computeNudgeDelta, isEditableKeyTarget } from "../../canvas/viewportInteraction";

const ptrCap = (el: HTMLDivElement, id: number, on: boolean) => {
  try {
    if (on) el.setPointerCapture(id);
    else if (el.hasPointerCapture(id)) el.releasePointerCapture(id);
  } catch {
    /* ignore */
  }
};

const rfTypeToElementType = (t?: string): "container" | "node" | "annotation" =>
  t === "awsContainer" ? "container" : t === "awsAnnotation" ? "annotation" : "node";

export interface UseViewportControlsOptions {
  previewActive: boolean;
  nodesRef: React.MutableRefObject<RfNode[]>;
  selectedIdsRef: React.MutableRefObject<string[]>;
  setNodes: React.Dispatch<React.SetStateAction<RfNode[]>>;
  getViewport: () => Viewport;
  setViewport: (vp: Viewport, opts?: { duration?: number }) => Promise<boolean> | boolean;
  zoomIn: (opts?: { duration?: number }) => Promise<boolean> | boolean;
  zoomOut: (opts?: { duration?: number }) => Promise<boolean> | boolean;
  onPinElements: (items: PinElementTarget[]) => void;
  onCopySelected?: (selectedIds: string[]) => void;
  onPasteClipboard?: () => void;
  onDuplicateSelected?: (selectedIds: string[]) => void;
}

export function useViewportControls({
  previewActive,
  nodesRef,
  selectedIdsRef,
  setNodes,
  getViewport,
  setViewport,
  zoomIn,
  zoomOut,
  onPinElements,
  onCopySelected,
  onPasteClipboard,
  onDuplicateSelected
}: UseViewportControlsOptions) {
  const [panningActive, setPanningActive] = useState(false);
  const [spaceHeld, setSpaceHeld] = useState(false);
  const spaceDownRef = useRef(false);
  const nudgeTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const pendingNudgeIdsRef = useRef<Set<string>>(new Set());
  const panDragRef = useRef<{
    pointerId: number;
    startClientX: number;
    startClientY: number;
    startVpX: number;
    startVpY: number;
    zoom: number;
  } | null>(null);

  useEffect(() => {
    const setSpace = (on: boolean) => {
      if (spaceDownRef.current === on) return;
      spaceDownRef.current = on;
      setSpaceHeld(on);
    };
    const onKeyUp = (e: KeyboardEvent) => { if (e.code === "Space") setSpace(false); };
    const onBlur = () => setSpace(false);
    const onKeyDown = (e: KeyboardEvent) => {
      if (isEditableKeyTarget(e.target)) return;
      if (e.code === "Space" && !e.ctrlKey && !e.metaKey && !e.altKey) {
        e.preventDefault();
        setSpace(true);
        return;
      }

      if (e.ctrlKey || e.metaKey) {
        const k = e.key.toLowerCase();
        if (k === "=" || k === "+" || k === "-" || k === "_") {
          e.preventDefault();
          void (k === "-" || k === "_" ? zoomOut : zoomIn)({ duration: 120 });
          return;
        }
        if (k === "a") {
          e.preventDefault();
          setNodes((prev) => prev.map((n) => (n.selected ? n : { ...n, selected: true })));
          return;
        }
        if (previewActive) return;
        const ids = selectedIdsRef.current;
        if (k === "c" && ids.length && onCopySelected) { e.preventDefault(); onCopySelected([...ids]); }
        else if (k === "v" && onPasteClipboard) { e.preventDefault(); onPasteClipboard(); }
        else if (k === "d" && ids.length && onDuplicateSelected) { e.preventDefault(); onDuplicateSelected([...ids]); }
        return;
      }

      if (previewActive) return;
      const delta = computeNudgeDelta(e.key, e.shiftKey), ids = selectedIdsRef.current;
      if (!delta || !ids.length) return;
      e.preventDefault();
      const idSet = new Set(ids);
      setNodes((prev) => prev.map((n) => (idSet.has(n.id) ? { ...n, position: { x: n.position.x + delta.dx, y: n.position.y + delta.dy } } : n)));
      ids.forEach((id) => pendingNudgeIdsRef.current.add(id));
      if (nudgeTimerRef.current) clearTimeout(nudgeTimerRef.current);
      nudgeTimerRef.current = setTimeout(() => {
        const commitIds = pendingNudgeIdsRef.current;
        pendingNudgeIdsRef.current = new Set();
        const targets: PinElementTarget[] = nodesRef.current.filter((n) => commitIds.has(n.id)).map((n) => ({ type: rfTypeToElementType(n.type), id: n.id, x: n.position.x, y: n.position.y }));
        if (targets.length) onPinElements(targets);
      }, 320);
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
      if (nudgeTimerRef.current) clearTimeout(nudgeTimerRef.current);
    };
  }, [previewActive, nodesRef, selectedIdsRef, setNodes, zoomIn, zoomOut, onPinElements, onCopySelected, onPasteClipboard, onDuplicateSelected]);

  const stopEv = (ev: React.SyntheticEvent) => {
    ev.preventDefault();
    ev.stopPropagation();
  };

  const panHandlers = {
    onMouseDownCapture: (ev: React.MouseEvent<HTMLDivElement>) => { if (ev.button === 0 && (ev.ctrlKey || spaceDownRef.current)) stopEv(ev); },
    onPointerDownCapture: (ev: React.PointerEvent<HTMLDivElement>) => {
      if (ev.button !== 0 || (!ev.ctrlKey && !spaceDownRef.current)) return;
      stopEv(ev);
      const vp = getViewport();
      panDragRef.current = { pointerId: ev.pointerId, startClientX: ev.clientX, startClientY: ev.clientY, startVpX: vp.x, startVpY: vp.y, zoom: vp.zoom };
      ptrCap(ev.currentTarget, ev.pointerId, true);
      setPanningActive(true);
    },
    onPointerMoveCapture: (ev: React.PointerEvent<HTMLDivElement>) => {
      const d = panDragRef.current;
      if (!d) return;
      stopEv(ev);
      void setViewport({ x: d.startVpX + ev.clientX - d.startClientX, y: d.startVpY + ev.clientY - d.startClientY, zoom: d.zoom }, { duration: 0 });
    },
    onPointerUpCapture: (ev: React.PointerEvent<HTMLDivElement>) => {
      const d = panDragRef.current;
      if (!d) return;
      ev.stopPropagation();
      panDragRef.current = null;
      ptrCap(ev.currentTarget, d.pointerId, false);
      setPanningActive(false);
    }
  };

  return { panningActive, spaceHeld, panHandlers };
}
