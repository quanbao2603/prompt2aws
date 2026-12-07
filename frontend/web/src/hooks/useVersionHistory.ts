/**
 * Version history modal state, single-step undo/redo stack, and keyboard shortcuts (`Ctrl+Z`, `Ctrl+Shift+Z`, `Ctrl+0`).
 */

import { useCallback, useEffect, useState, type MutableRefObject } from "react";

import type { DocumentApiPort } from "../api/client";
import type { VersionSummary } from "../api/types";
import type { CaptureConflictFn } from "./useConflictRecovery";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface UseVersionHistoryOptions {
  api: DocumentApiPort;
  versions: VersionSummary[];
  redoStack: string[];
  setRedoStack: React.Dispatch<React.SetStateAction<string[]>>;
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
  versions,
  redoStack,
  setRedoStack,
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
    (versionId: string, pushCurrentToRedo = false) =>
      enqueueWrite(async () => {
        const cur = latestDocRef.current;
        if (!cur.docId) return;
        setBusy(true);
        try {
          const currentTopVersion = versions[0]?.version_id;
          await api.restoreVersion(cur.docId, versionId, cur.revision);
          if (pushCurrentToRedo && currentTopVersion) {
            setRedoStack((prev) => [currentTopVersion, ...prev]);
          }
          await refreshAll(cur.docId);
          showInfo(`Restored snapshot ${versionId} as a new non-destructive revision.`);
        } catch (err) {
          if (!onRevisionConflict?.(err, { source: "version_restore", docId: cur.docId, expectedRevision: cur.revision })) {
            showError(err);
          }
        } finally {
          setBusy(false);
        }
      }),
    [api, enqueueWrite, latestDocRef, versions, setRedoStack, refreshAll, setBusy, showInfo, showError, onRevisionConflict]
  );

  const canUndo = versions.length >= 2;
  const canRedo = redoStack.length > 0;

  const handleUndo = useCallback(() => {
    if (!canUndo) return;
    const prevVersion = versions[1];
    if (prevVersion) {
      void handleRestoreVersion(prevVersion.version_id, true);
    }
  }, [canUndo, versions, handleRestoreVersion]);

  const handleRedo = useCallback(() => {
    if (!canRedo) return;
    const [target, ...rest] = redoStack;
    setRedoStack(rest);
    if (target) {
      void handleRestoreVersion(target, false);
    }
  }, [canRedo, redoStack, setRedoStack, handleRestoreVersion]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT")
      ) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) {
          handleRedo();
        } else {
          handleUndo();
        }
      } else if ((e.ctrlKey || e.metaKey) && e.key === "0") {
        e.preventDefault();
        triggerFit();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleUndo, handleRedo, triggerFit]);

  return {
    versionsOpen,
    setVersionsOpen,
    canUndo,
    canRedo,
    handleRestoreVersion,
    handleUndo,
    handleRedo
  };
}
