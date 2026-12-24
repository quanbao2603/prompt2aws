/**
 * Thin workspace orchestrator composing the 4 cohesive domain hooks:
 * `useWorkspaceSession`, `useCatalogIndex`, `useDocumentHistoryState`, and `useActiveDocumentState`.
 */

import { useCallback, useEffect } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import { isExampleDocument, isExampleDocumentId } from "../../canvas/docHelpers";
import { useActiveDocumentState, type CommitDocFn, type CommitDocOptions, type LatestDocSnapshot } from "./useActiveDocumentState";
import { useCatalogIndex } from "./useCatalogIndex";
import { useDocumentHistoryState } from "./useDocumentHistoryState";
import { useWorkspaceSession, type WorkspaceBannerState } from "./useWorkspaceSession";

export { isExampleDocument, isExampleDocumentId };
export type { CommitDocFn, CommitDocOptions, LatestDocSnapshot, WorkspaceBannerState };

export interface UseWorkspaceDocsOptions {
  api: LocalCanvasApiPort;
  setBusy: (busy: boolean) => void;
  triggerFit: () => void;
  onClearSelection: () => void;
}

export function useWorkspaceDocs({
  api,
  setBusy,
  triggerFit,
  onClearSelection
}: UseWorkspaceDocsOptions) {
  const session = useWorkspaceSession(api);
  const catalog = useCatalogIndex({
    api,
    showInfo: session.showInfo,
    showError: session.showError
  });
  const history = useDocumentHistoryState(api);
  const doc = useActiveDocumentState({
    api,
    session,
    history,
    onClearSelection,
    setBusy,
    triggerFit
  });

  const { refreshCatalogIndex } = catalog;
  const { refreshDocuments } = doc;
  const { showError, subscribeSessionEvents } = session;

  const refreshAll = useCallback(
    async (preferredDocId?: string, opts?: { autoResetExample?: boolean }) => {
      try {
        await Promise.all([
          refreshCatalogIndex(),
          refreshDocuments(preferredDocId, opts)
        ]);
      } catch (err) {
        showError(err);
      }
    },
    [refreshCatalogIndex, refreshDocuments, showError]
  );

  useEffect(() => {
    void refreshAll(undefined, { autoResetExample: true });
  }, [api]);

  useEffect(() => {
    return subscribeSessionEvents((ev) => {
      if (ev.type === "online") {
        void refreshAll();
      }
    });
  }, [subscribeSessionEvents, refreshAll]);

  return {
    catalog,
    session,
    doc,
    history,
    refreshAll
  };
}
