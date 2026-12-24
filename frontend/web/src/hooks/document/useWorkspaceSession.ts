/**
 * Workspace session hub: SSE event pub-sub, URL hash deep-link sync,
 * online/offline status, and toast/banner notifications (`S4-4`).
 */

import { useCallback, useEffect, useRef, useState } from "react";

import type { EventStreamPort } from "../../api/client";
import type { SseEnvelope, WorkbenchTab } from "../../api/types";
import {
  readDeepLinkFromLocation,
  writeRouteToLocation,
  type DeepLinkLocation
} from "../../canvas/docHelpers";
import { useToastQueue } from "../useToastQueue";

export interface SyncLocationOptions {
  tab?: WorkbenchTab;
  home?: boolean;
  push?: boolean;
}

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
  const initialLink = readDeepLinkFromLocation();
  const [deepLinkProposalId, setDeepLinkProposalId] = useState<string>(() => initialLink.proposalId);
  const pendingProposalIdRef = useRef<string>(initialLink.proposalId);
  const lastHashTargetRef = useRef<{
    docId: string;
    pageId?: string;
    tab: WorkbenchTab;
    home: boolean;
  }>({
    docId: initialLink.docId,
    pageId: initialLink.pageId || undefined,
    tab: initialLink.tab,
    home: initialLink.home
  });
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

  const syncLocationHash = useCallback(
    (docId: string, pageId?: string, opts?: SyncLocationOptions) => {
      const effectiveTab = opts?.tab ?? lastHashTargetRef.current.tab;
      const effectiveHome = docId
        ? false
        : (opts?.home ?? (effectiveTab === "canvas" ? lastHashTargetRef.current.home : false));
      lastHashTargetRef.current = { docId, pageId, tab: effectiveTab, home: effectiveHome };
      writeRouteToLocation({
        docId,
        pageId,
        tab: effectiveTab,
        home: effectiveHome,
        proposalId: pendingProposalIdRef.current || (docId ? undefined : null),
        push: opts?.push
      });
    },
    []
  );

  const clearDeepLinkProposal = useCallback(() => {
    pendingProposalIdRef.current = "";
    setDeepLinkProposalId("");
    const cur = lastHashTargetRef.current;
    writeRouteToLocation({
      docId: cur.docId,
      pageId: cur.docId ? cur.pageId : undefined,
      tab: cur.tab,
      home: cur.home,
      proposalId: null
    });
  }, []);

  const readAndSyncDeepLink = useCallback((): DeepLinkLocation => {
    const deepLink = readDeepLinkFromLocation();
    lastHashTargetRef.current = {
      docId: deepLink.docId,
      pageId: deepLink.pageId || undefined,
      tab: deepLink.tab,
      home: deepLink.home
    };
    if (deepLink.proposalId) {
      pendingProposalIdRef.current = deepLink.proposalId;
      setDeepLinkProposalId(deepLink.proposalId);
    }
    return deepLink;
  }, []);

  useEffect(() => {
    const onLocationChange = () => {
      const next = readDeepLinkFromLocation();
      lastHashTargetRef.current = {
        docId: next.docId,
        pageId: next.pageId || undefined,
        tab: next.tab,
        home: next.home
      };
      if (next.proposalId !== pendingProposalIdRef.current) {
        pendingProposalIdRef.current = next.proposalId;
        setDeepLinkProposalId(next.proposalId);
      }
      emitSessionEvent({ type: "hash_change", link: next });
    };
    window.addEventListener("popstate", onLocationChange);
    window.addEventListener("hashchange", onLocationChange);
    return () => {
      window.removeEventListener("popstate", onLocationChange);
      window.removeEventListener("hashchange", onLocationChange);
    };
  }, [emitSessionEvent]);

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
