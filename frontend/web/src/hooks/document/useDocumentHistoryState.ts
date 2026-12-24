/**
 * Version history list and Rust-backed logical undo/redo cursor state (`S4-4`).
 */

import { useCallback, useRef, useState, type SetStateAction } from "react";

import type { DocumentReadApiPort } from "../../api/client";
import type { HistoryCursorDto, VersionSummary } from "../../api/types";

export type DocumentHistoryApiPort = Pick<
  DocumentReadApiPort,
  "listVersions" | "getCachedHistoryCursor"
>;

export function useDocumentHistoryState(api: DocumentHistoryApiPort) {
  const [versions, setVersions] = useState<VersionSummary[]>([]);
  const [historyCursor, setHistoryCursor] = useState<HistoryCursorDto | null>(null);
  const docIdRef = useRef("");

  const syncVersions = useCallback(
    (next: SetStateAction<VersionSummary[]>, explicitDocId?: string) => {
      const targetId = explicitDocId ?? docIdRef.current;
      if (explicitDocId !== undefined) docIdRef.current = explicitDocId;
      setVersions(next);
      setHistoryCursor(targetId ? api.getCachedHistoryCursor(targetId) : null);
    },
    [api]
  );

  const refreshVersions = useCallback(
    async (docId: string) => {
      docIdRef.current = docId;
      const vers = await api.listVersions(docId);
      setVersions(vers);
      setHistoryCursor(docId ? api.getCachedHistoryCursor(docId) : null);
      return vers;
    },
    [api]
  );

  const clearHistoryState = useCallback(() => {
    docIdRef.current = "";
    setVersions([]);
    setHistoryCursor(null);
  }, []);

  return {
    versions,
    historyCursor,
    setHistoryCursor,
    syncVersions,
    refreshVersions,
    clearHistoryState
  };
}
