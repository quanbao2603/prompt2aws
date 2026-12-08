/**
 * Version history modal state, Rust-backed logical undo/redo, and keyboard shortcuts (`Ctrl+Z`, `Ctrl+Shift+Z`, `Ctrl+0`).
 */

import { useCallback, useEffect, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import type { DocumentApiPort } from "../api/client";
import type { HistoryCursorDto } from "../api/types";
import type { CaptureConflictFn } from "./useConflictRecovery";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface UseVersionHistoryOptions {
  api: DocumentApiPort;
  historyCursor: HistoryCursorDto | null;
  setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>;
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  triggerFit: () => void;
  setBusy: (busy: boolean) => void;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onRevisionConflict?: CaptureConflictFn;
}

export function useVersionHistory({
  api,
  historyCursor,
  setHistoryCursor,
  latestDocRef,
  enqueueWrite,
  refreshAll,
  triggerFit,
  setBusy,
  showInfo,
  showError,
  onRevisionConflict
}: UseVersionHistoryOptions) {
  const [versionsOpen, setVersionsOpen] = useState(false);

  const handleRestoreVersion = useCallback(
    (versionId: string) =>
      enqueueWrite(async () =>
        (await import("./documentMutationActions")).execRestoreVersion({
          api, versionId, cur: latestDocRef.current,
          refreshAll, setBusy, showInfo, showError, onRevisionConflict
        })
      ),
    [api, enqueueWrite, latestDocRef, refreshAll, setBusy, showInfo, showError, onRevisionConflict]
  );

  const canUndo = Boolean(historyCursor?.can_undo);
  const canRedo = Boolean(historyCursor?.can_redo);

  const handleUndo = useCallback(() => {
    if (!canUndo) return;
    void enqueueWrite(async () =>
      (await import("./documentMutationActions")).execUndoDocument({
        api, cur: latestDocRef.current, setHistoryCursor,
        refreshAll, setBusy, showInfo, showError, onRevisionConflict
      })
    );
  }, [canUndo, api, enqueueWrite, latestDocRef, setHistoryCursor, refreshAll, setBusy, showInfo, showError, onRevisionConflict]);

  const handleRedo = useCallback(() => {
    if (!canRedo) return;
    void enqueueWrite(async () =>
      (await import("./documentMutationActions")).execRedoDocument({
        api, cur: latestDocRef.current, setHistoryCursor,
        refreshAll, setBusy, showInfo, showError, onRevisionConflict
      })
    );
  }, [canRedo, api, enqueueWrite, latestDocRef, setHistoryCursor, refreshAll, setBusy, showInfo, showError, onRevisionConflict]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (!(e.ctrlKey || e.metaKey) || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      const k = e.key.toLowerCase();
      if (k === "z") { e.preventDefault(); if (e.shiftKey) handleRedo(); else handleUndo(); }
      else if (k === "0") { e.preventDefault(); triggerFit(); }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleUndo, handleRedo, triggerFit]);

  return { versionsOpen, setVersionsOpen, canUndo, canRedo, handleRestoreVersion, handleUndo, handleRedo };
}
