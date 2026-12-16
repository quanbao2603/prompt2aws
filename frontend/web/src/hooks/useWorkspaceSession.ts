/**
 * Workspace session hub: SSE event pub-sub, URL hash deep-link sync,
 * online/offline status, and toast/banner notifications (`S4-4`).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { EventStreamPort } from "../api/client";
import type { SseEnvelope } from "../api/types";
import {
  readDeepLinkFromLocation,
  readProposalIdFromHash,
  writeDocIdToHash,
  type DeepLinkLocation
} from "../canvas/docHelpers";
import { useToastQueue } from "./useToastQueue";

export interface WorkspaceBannerState {
  kind: "info" | "error";
  text: string;
  code?: string;
}

export type WorkspaceSessionEvent =
  | { type: "sse"; envelope: SseEnvelope }
  | { type: "sse_status"; connected: boolean }
  | { type: "hash_change"; link: DeepLinkLocation }
  | { type: "online" }
  | { type: "doc_loading" };

export type WorkspaceSessionListener = (event: WorkspaceSessionEvent) => void;

function extractErrorCode(err: unknown): string | undefined {
  if (err && typeof err === "object" && "code" in err && typeof (err as { code?: unknown }).code === "string") {
    return (err as { code: string }).code;
  }
  return undefined;
}

export function useWorkspaceSession(api: EventStreamPort) {
  const [browserOffline, setBrowserOffline] = useState(
    typeof navigator !== "undefined" ? !navigator.onLine : false
  );
  const [banner, setBanner] = useState<WorkspaceBannerState | null>(null);
  const [deepLinkProposalId, setDeepLinkProposalId] = useState<string>(() => readProposalIdFromHash());
  const pendingProposalIdRef = useRef<string>(readProposalIdFromHash());
  const lastHashTargetRef = useRef<{ docId: string; pageId?: string }>({ docId: "" });
  const listenersRef = useRef<Set<WorkspaceSessionListener>>(new Set());
  const { toasts, pushToast, dismissToast, pauseToast, resumeToast } = useToastQueue();

  const emitSessionEvent = useCallback((event: WorkspaceSessionEvent) => {
    for (const listener of listenersRef.current) {
      listener(event);
    }
  }, []);

  const subscribeSessionEvents = useCallback((listener: WorkspaceSessionListener) => {
    listenersRef.current.add(listener);
    return () => {
      listenersRef.current.delete(listener);
    };
  }, []);

  const showInfo = useCallback(
    (text: string) => {
      setBanner({ kind: "info", text });
      pushToast("info", text);
    },
    [pushToast]
  );

  const showError = useCallback((err: unknown) => {
    const code = extractErrorCode(err);
    const text = err instanceof Error ? err.message : String(err);
    setBanner({ kind: "error", text, ...(code ? { code } : {}) });
  }, []);

  const syncLocationHash = useCallback((docId: string, pageId?: string) => {
    lastHashTargetRef.current = { docId, pageId };
    writeDocIdToHash(
      docId,
      pageId,
      pendingProposalIdRef.current || (docId ? undefined : null)
    );
  }, []);

  const clearDeepLinkProposal = useCallback(() => {
    pendingProposalIdRef.current = "";
    setDeepLinkProposalId("");
    const cur = lastHashTargetRef.current;
    writeDocIdToHash(cur.docId, cur.docId ? cur.pageId : undefined, null);
  }, []);

  const readAndSyncDeepLink = useCallback((): DeepLinkLocation => {
    const deepLink = readDeepLinkFromLocation();
    if (deepLink.proposalId) {
      pendingProposalIdRef.current = deepLink.proposalId;
      setDeepLinkProposalId(deepLink.proposalId);
    }
    return deepLink;
  }, []);

  useEffect(() => {
    const onHashChange = () => {
      const next = readAndSyncDeepLink();
      emitSessionEvent({ type: "hash_change", link: next });
    };
    window.addEventListener("hashchange", onHashChange);
    return () => window.removeEventListener("hashchange", onHashChange);
  }, [readAndSyncDeepLink, emitSessionEvent]);

  useEffect(() => {
    return api.subscribeEvents(
      (envelope) => {
        emitSessionEvent({ type: "sse", envelope });
      },
      {
        onStatusChange: (connected) => emitSessionEvent({ type: "sse_status", connected }),
        onSessionExpired: () =>
          setBanner({
            kind: "error",
            code: "SESSION_EXPIRED",
            text: "Session expired. Reload page to refresh token."
          })
      }
    );
  }, [api, emitSessionEvent]);

  useEffect(() => {
    const onOffline = () => setBrowserOffline(true);
    const onOnline = () => {
      setBrowserOffline(false);
      emitSessionEvent({ type: "online" });
    };
    window.addEventListener("offline", onOffline);
    window.addEventListener("online", onOnline);
    return () => {
      window.removeEventListener("offline", onOffline);
      window.removeEventListener("online", onOnline);
    };
  }, [emitSessionEvent]);

  return {
    browserOffline,
    banner,
    setBanner,
    showInfo,
    showError,
    toasts,
    dismissToast,
    pauseToast,
    resumeToast,
    deepLinkProposalId,
    clearDeepLinkProposal,
    syncLocationHash,
    readAndSyncDeepLink,
    subscribeSessionEvents,
    emitSessionEvent
  };
}
