import { useCallback, useEffect, useRef, useState } from "react";

import type { LocalCanvasApiPort } from "../api/client";
import type { ArchitectureDocument, DocumentSummary } from "../api/types";
import type { CollabRuntimeDocSlice } from "../collab/collabController";
import type { CollabPeerInfo } from "../collab/p2pCrypto";
import type { CollabRemoteCursor, CollabStatus } from "../collab/p2pCollab";
import type { LatestDocSnapshot } from "../canvas/canvasStateTypes";

export interface CollabDocSlice {
  activeDocId: string;
  activeDoc: ArchitectureDocument | null;
  activePageId: string;
  topoFp: string;
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  documents: DocumentSummary[];
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
}

export interface UseCollabSessionOptions {
  api: Pick<LocalCanvasApiPort, "saveDocument">;
  doc: CollabDocSlice;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
}

const CURSOR_TTL_MS = 8000;
const COLORS = ["#818cf8", "#34d399", "#f59e0b", "#38bdf8", "#fb7185", "#a78bfa", "#2dd4bf", "#f97316"];

type Runtime = ReturnType<typeof import("../collab/collabController").createCollabRuntime>;

export function useCollabSession({ api, doc, refreshAll, showInfo, showError }: UseCollabSessionOptions) {
  const [localPeer, setLocalPeer] = useState<CollabPeerInfo>(() => ({ id: "", name: "Guest", color: "#818cf8" }));
  const [status, setStatus] = useState<CollabStatus>("idle");
  const [role, setRole] = useState<"host" | "guest" | null>(null);
  const [inviteCode, setInviteCode] = useState("");
  const [replyCode, setReplyCode] = useState("");
  const [remotePeer, setRemotePeer] = useState<CollabPeerInfo | null>(null);
  const [remoteCursors, setRemoteCursors] = useState<CollabRemoteCursor[]>([]);
  const [syncState, setSyncState] = useState<"idle" | "syncing" | "synced">("idle");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const runtimeRef = useRef<Runtime | null>(null);
  const peerRef = useRef(localPeer);
  const remotePeerRef = useRef(remotePeer);
  const docSliceRef = useRef<CollabRuntimeDocSlice & { refreshAll: typeof refreshAll }>({
    latestDocRef: doc.latestDocRef,
    documents: doc.documents,
    enqueueWrite: doc.enqueueWrite,
    refreshAll
  });
  docSliceRef.current = { latestDocRef: doc.latestDocRef, documents: doc.documents, enqueueWrite: doc.enqueueWrite, refreshAll };
  peerRef.current = localPeer;
  remotePeerRef.current = remotePeer;

  const ensureRuntime = useCallback(async (): Promise<Runtime> => {
    const mod = await import("../collab/collabController");
    if (!peerRef.current.id) {
      const peer = mod.makeInitialPeer();
      peerRef.current = peer;
      setLocalPeer(peer);
    }
    if (runtimeRef.current) return runtimeRef.current;
    const rt = mod.createCollabRuntime({
      api,
      doc: {
        latestDocRef: docSliceRef.current.latestDocRef,
        documents: docSliceRef.current.documents,
        enqueueWrite: docSliceRef.current.enqueueWrite
      },
      refreshAll: (id) => docSliceRef.current.refreshAll(id),
      showInfo,
      showError,
      getPeer: () => peerRef.current,
      getRemotePeer: () => remotePeerRef.current,
      setStatus,
      setRole,
      setInviteCode,
      setReplyCode,
      setRemotePeer,
      setRemoteCursors,
      setSyncState,
      setError,
      setBusy
    });
    runtimeRef.current = rt;
    return rt;
  }, [api, showInfo, showError]);

  const startJoining = useCallback(() => {
    if (runtimeRef.current) {
      runtimeRef.current.startJoining();
    } else {
      setError(null);
      setInviteCode("");
      setReplyCode("");
      setStatus("joining");
      setRole("guest");
    }
  }, []);

  const updateName = useCallback((raw: string) => {
    const trimmed = raw.trim().slice(0, 32);
    if (!trimmed) return;
    const next = { ...peerRef.current, name: trimmed };
    peerRef.current = next;
    setLocalPeer(next);
    runtimeRef.current?.notifyPeerHello(next);
  }, []);

  const cycleColor = useCallback(() => {
    const idx = COLORS.indexOf(peerRef.current.color);
    const next = { ...peerRef.current, id: peerRef.current.id || "local", color: COLORS[(idx + 1) % COLORS.length] };
    peerRef.current = next;
    setLocalPeer(next);
    runtimeRef.current?.notifyPeerHello(next);
  }, []);

  const disconnect = useCallback(() => {
    if (runtimeRef.current) {
      runtimeRef.current.disconnect();
    } else {
      setStatus("idle");
      setRole(null);
      setInviteCode("");
      setReplyCode("");
      setRemotePeer(null);
      setError(null);
    }
  }, []);

  useEffect(() => {
    if (status !== "connected" || !runtimeRef.current) return;
    runtimeRef.current.onLocalDocChange(doc.activeDoc, doc.activePageId);
  }, [status, doc.activeDoc, doc.topoFp, doc.activePageId]);

  useEffect(() => {
    if (remoteCursors.length === 0) return undefined;
    const iv = window.setInterval(() => {
      const cutoff = Date.now() - CURSOR_TTL_MS;
      setRemoteCursors((prev) => {
        const next = prev.filter((c) => c.updatedAt >= cutoff);
        return next.length === prev.length ? prev : next;
      });
    }, 2000);
    return () => window.clearInterval(iv);
  }, [remoteCursors.length]);

  useEffect(() => () => {
    runtimeRef.current?.closeOnUnmount();
    runtimeRef.current = null;
  }, []);

  return {
    localPeer, status, role, inviteCode, replyCode, remotePeer, remoteCursors, syncState, error, busy,
    connected: status === "connected",
    ensurePeer: async () => { await ensureRuntime(); },
    updateName, cycleColor, startJoining,
    startHosting: async () => { (await ensureRuntime()).startHosting(); },
    completeHostHandshake: async (c: string) => { (await ensureRuntime()).completeHostHandshake(c); },
    generateGuestReply: async (c: string) => { (await ensureRuntime()).generateGuestReply(c); },
    pushCurrentCanvas: async () => { (await ensureRuntime()).pushCurrentCanvas(); },
    sendPointer: (x: number, y: number) => { runtimeRef.current?.sendPointer(x, y); },
    clearPointer: () => { runtimeRef.current?.clearPointer(); },
    disconnect
  };
}
