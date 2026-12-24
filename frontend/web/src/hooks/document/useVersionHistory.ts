/**
 * Version history modal state, Rust-backed logical undo/redo, and keyboard shortcuts (`Ctrl+Z`, `Ctrl+Y`, `Ctrl+0`).
 */

import { useCallback, useEffect, useState, type Dispatch, type MutableRefObject, type SetStateAction } from "react";

import type { DocumentApiPort } from "../../api/client";
import type { HistoryCursorDto } from "../../api/types";
import type { CaptureConflictFn } from "../ai/useConflictRecovery";
import type { DocMutationCtx } from "../actions/documentMutationActions";
import type { LatestDocSnapshot } from "./useWorkspaceDocs";

export interface UseVersionHistoryOptions {
  api: DocumentApiPort;
  historyCursor: HistoryCursorDto | null;
  setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>;
  latestDocRef: MutableRefObject<LatestDocSnapshot>;
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
  commitDocState?: DocMutationCtx["commitDocState"];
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
  commitDocState,
  refreshAll,
  triggerFit,
  setBusy,
  showInfo,
  showError,
  onRevisionConflict
}: UseVersionHistoryOptions) {
  const [versionsOpen, setVersionsOpen] = useState(false);

  const canUndo = Boolean(historyCursor?.can_undo);
  const canRedo = Boolean(historyCursor?.can_redo);

  const runHist = useCallback(
    (fn: (m: typeof import("../actions/documentMutationActions"), args: {
      api: DocumentApiPort; cur: LatestDocSnapshot; commitDocState?: DocMutationCtx["commitDocState"];
      setHistoryCursor?: Dispatch<SetStateAction<HistoryCursorDto | null>>; refreshAll: (id?: string) => Promise<void>;
      setBusy: (b: boolean) => void; showInfo: (s: string) => void; showError: (e: unknown) => void; onRevisionConflict?: CaptureConflictFn;
    }) => Promise<void>) =>
      enqueueWrite(async () =>
        fn(await import("../actions/documentMutationActions"), {
          api, cur: latestDocRef.current, commitDocState, setHistoryCursor,
          refreshAll, setBusy, showInfo, showError, onRevisionConflict
        })
      ),
    [api, enqueueWrite, latestDocRef, commitDocState, setHistoryCursor, refreshAll, setBusy, showInfo, showError, onRevisionConflict]
  );

  const handleRestoreVersion = useCallback(
    (versionId: string) => runHist((m, a) => m.execRestoreVersion({ ...a, versionId })),
    [runHist]
  );
  const handleUndo = useCallback(() => { if (canUndo) void runHist((m, a) => m.execUndoDocument(a)); }, [canUndo, runHist]);
  const handleRedo = useCallback(() => { if (canRedo) void runHist((m, a) => m.execRedoDocument(a)); }, [canRedo, runHist]);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const el = e.target as HTMLElement | null;
      const tag = el?.tagName;
      if (!(e.ctrlKey || e.metaKey) || el?.isContentEditable || tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      const k = e.key.toLowerCase();
      if (k === "z" && !e.shiftKey) { e.preventDefault(); handleUndo(); }
      else if (k === "y" && !e.shiftKey) { e.preventDefault(); handleRedo(); }
      else if (k === "0") { e.preventDefault(); triggerFit(); }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleUndo, handleRedo, triggerFit]);

  return { versionsOpen, setVersionsOpen, canUndo, canRedo, handleRestoreVersion, handleUndo, handleRedo };
}
