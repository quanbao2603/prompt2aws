import type { LocalCanvasApiPort } from "../api/client";
import type { ArchitectureDocument, DocumentSummary } from "../api/types";
import {
  COLLAB_COLORS,
  generateGuestIdentity,
  hashDocContent,
  randomPeerId,
  type CollabPeerInfo
} from "./p2pCrypto";
import {
  P2pCollabSession,
  type CollabRemoteCursor,
  type CollabStatus,
  type CollabWireMessage
} from "./p2pCollab";
import type { LatestDocSnapshot } from "../canvas/canvasStateTypes";

export interface CollabRuntimeDocSlice {
  latestDocRef: React.MutableRefObject<LatestDocSnapshot>;
  documents: DocumentSummary[];
  enqueueWrite: (task: () => Promise<void>) => Promise<void>;
}

export interface CollabRuntimeDeps {
  api: Pick<LocalCanvasApiPort, "saveDocument">;
  doc: CollabRuntimeDocSlice;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  getPeer: () => CollabPeerInfo;
  getRemotePeer: () => CollabPeerInfo | null;
  setStatus: (s: CollabStatus | ((prev: CollabStatus) => CollabStatus)) => void;
  setRole: (r: "host" | "guest" | null) => void;
  setInviteCode: (c: string) => void;
  setReplyCode: (c: string) => void;
  setRemotePeer: (p: CollabPeerInfo | null) => void;
  setRemoteCursors: (fn: (prev: CollabRemoteCursor[]) => CollabRemoteCursor[]) => void;
  setSyncState: (s: "idle" | "syncing" | "synced") => void;
  setError: (e: string | null) => void;
  setBusy: (b: boolean) => void;
}

const CURSOR_SEND_INTERVAL_MS = 50;

export function makeInitialPeer(): CollabPeerInfo {
  const id = randomPeerId();
  const idx = (parseInt(id.slice(0, 2), 16) % COLLAB_COLORS.length) || 0;
  return { ...generateGuestIdentity(), id, color: COLLAB_COLORS[idx] };
}

export function createCollabRuntime(deps: CollabRuntimeDeps) {
  let session: P2pCollabSession | null = null;
  let role: "host" | "guest" | null = null;
  let collabDocId: string | null = null;
  let lastHash = "";
  let applyingRemote = false;
  let lastCursorSent = 0;

  const sendWire = async (msg: CollabWireMessage) => {
    try {
      await session?.sendEncrypted(msg);
    } catch {
      // best-effort transport
    }
  };

  const broadcastCurrentDoc = async () => {
    const snap = deps.doc.latestDocRef.current;
    if (!session || !session.isOpen() || !snap.doc || !role) return;
    const savedId = collabDocId;
    const cleanDoc: ArchitectureDocument = {
      ...snap.doc,
      meta: { ...snap.doc.meta, id: "shared_canvas" }
    };
    const h = hashDocContent(cleanDoc);
    lastHash = h;
    deps.setSyncState("syncing");
    await sendWire({
      kind: "doc_sync",
      senderId: deps.getPeer().id,
      contentHash: h,
      pageId: snap.pageId,
      document: cleanDoc
    });
    deps.setSyncState("synced");
    if (savedId) collabDocId = savedId;
  };

  const applyRemoteDocument = async (msg: Extract<CollabWireMessage, { kind: "doc_sync" }>) => {
    if (msg.contentHash === lastHash) return;
    applyingRemote = true;
    lastHash = msg.contentHash;
    deps.setSyncState("syncing");
    try {
      await deps.doc.enqueueWrite(async () => {
        const cur = deps.doc.latestDocRef.current;
        const nextId = collabDocId || `collab_${randomPeerId().slice(0, 8)}`;
        const sourceDoc = msg.document;
        const docPayload: ArchitectureDocument = {
          ...sourceDoc,
          meta: { ...sourceDoc.meta, id: nextId, title: sourceDoc.meta.title || "Collaborative Canvas" }
        };
        const existingSummary = deps.doc.documents.find((d) => d.id === nextId);
        const expectedRev =
          cur.docId === nextId ? cur.revision : existingSummary ? existingSummary.document_revision : null;
        collabDocId = nextId;
        const saved = await deps.api.saveDocument(
          docPayload,
          expectedRev,
          `Synced from ${deps.getRemotePeer()?.name ?? "collaborator"}`,
          { approveDestructive: true }
        );
        await deps.refreshAll(saved.document.id);
        const updated = deps.doc.latestDocRef.current.doc;
        if (updated) {
          lastHash = hashDocContent(updated);
        }
        deps.setSyncState("synced");
        deps.showInfo(`Synced changes from ${deps.getRemotePeer()?.name ?? "collaborator"}.`);
      });
    } catch (err) {
      deps.showError(err);
    } finally {
      applyingRemote = false;
    }
  };

  const bindSession = (next: P2pCollabSession, runRole: "host" | "guest") => {
    session = next;
    role = runRole;
    deps.setRole(runRole);
  };

  const buildSession = (runRole: "host" | "guest"): P2pCollabSession => {
    const created = new P2pCollabSession({
      callbacks: {
        onStateChange: (connected) => {
          if (connected) {
            deps.setStatus("connected");
            deps.setError(null);
            void created.sendEncrypted({ kind: "hello", peer: deps.getPeer() });
            if (runRole === "host") window.setTimeout(() => void broadcastCurrentDoc(), 120);
          } else {
            deps.setStatus((prev) => (prev === "connected" ? "idle" : prev));
          }
        },
        onPeerChange: (peer) => deps.setRemotePeer(peer),
        onMessage: (msg) => {
          if (msg.kind === "hello") {
            deps.setRemotePeer(msg.peer);
          } else if (msg.kind === "cursor") {
            const peerName = deps.getRemotePeer()?.name ?? "Peer";
            const peerColor = deps.getRemotePeer()?.color ?? "#818cf8";
            deps.setRemoteCursors((prev) => {
              const rest = prev.filter((c) => c.peerId !== msg.peerId);
              if (!msg.active) return rest;
              return [...rest, {
                peerId: msg.peerId,
                name: msg.peerName || peerName,
                color: msg.peerColor || peerColor,
                pageId: msg.pageId,
                x: msg.x,
                y: msg.y,
                updatedAt: Date.now()
              }];
            });
          } else if (msg.kind === "doc_sync") {
            void applyRemoteDocument(msg);
          } else if (msg.kind === "bye") {
            deps.setRemotePeer(null);
            deps.setRemoteCursors(() => []);
          }
        },
        onError: (err) => deps.setError(err.message)
      }
    });
    bindSession(created, runRole);
    return created;
  };

  const startHosting = async () => {
    const curDoc = deps.doc.latestDocRef.current;
    if (!curDoc.doc) {
      deps.setError("Open or create a canvas first to host a session.");
      return;
    }
    collabDocId = curDoc.doc.meta.id;
    deps.setBusy(true);
    deps.setError(null);
    try {
      const created = buildSession("host");
      deps.setStatus("hosting");
      deps.setInviteCode("");
      deps.setReplyCode("");
      deps.setInviteCode(await created.startHost(deps.getPeer()));
    } catch (err) {
      deps.setError(err instanceof Error ? err.message : "Collaboration error");
      deps.setStatus("idle");
    } finally {
      deps.setBusy(false);
    }
  };

  const completeHostHandshake = async (code: string) => {
    if (!session) return;
    deps.setBusy(true);
    deps.setError(null);
    try {
      await session.acceptReply(code.trim());
      deps.showInfo("Connecting P2P E2EE tunnel...");
    } catch (err) {
      deps.setError(err instanceof Error ? err.message : "Invalid reply code");
    } finally {
      deps.setBusy(false);
    }
  };

  const startJoining = () => {
    deps.setError(null);
    deps.setInviteCode("");
    deps.setReplyCode("");
    deps.setStatus("joining");
    role = "guest";
    deps.setRole("guest");
  };

  const generateGuestReply = async (inviteCode: string) => {
    collabDocId = null;
    deps.setBusy(true);
    deps.setError(null);
    try {
      const created = buildSession("guest");
      deps.setStatus("joining");
      deps.setReplyCode("");
      deps.setReplyCode(await created.joinWithInvite(inviteCode.trim(), deps.getPeer()));
    } catch (err) {
      deps.setError(err instanceof Error ? err.message : "Collaboration error");
      deps.setStatus("idle");
    } finally {
      deps.setBusy(false);
    }
  };

  const sendPointer = (x: number, y: number) => {
    const now = Date.now();
    if (now - lastCursorSent < CURSOR_SEND_INTERVAL_MS) return;
    lastCursorSent = now;
    const pageId = deps.doc.latestDocRef.current.pageId || "page_main";
    const peer = deps.getPeer();
    void sendWire({ kind: "cursor", peerId: peer.id, peerName: peer.name, peerColor: peer.color, pageId, x, y, active: true });
  };

  const clearPointer = () => {
    const pageId = deps.doc.latestDocRef.current.pageId || "page_main";
    const peer = deps.getPeer();
    void sendWire({ kind: "cursor", peerId: peer.id, peerName: peer.name, peerColor: peer.color, pageId, x: 0, y: 0, active: false });
  };

  const disconnect = () => {
    void sendWire({ kind: "bye", peerId: deps.getPeer().id }).finally(() => {
      session?.close();
      session = null;
      role = null;
      collabDocId = null;
      lastHash = "";
      deps.setStatus("idle");
      deps.setRole(null);
      deps.setInviteCode("");
      deps.setReplyCode("");
      deps.setRemotePeer(null);
      deps.setRemoteCursors(() => []);
      deps.setSyncState("idle");
      deps.setError(null);
    });
  };

  const onLocalDocChange = (activeDoc: ArchitectureDocument | null, activePageId: string) => {
    if (!session || !session.isOpen() || !role || !activeDoc || applyingRemote) return;
    if (collabDocId && activeDoc.meta.id !== collabDocId) return;
    const cleanDoc: ArchitectureDocument = { ...activeDoc, meta: { ...activeDoc.meta, id: "shared_canvas" } };
    const h = hashDocContent(cleanDoc);
    if (h === lastHash) return;
    lastHash = h;
    void sendWire({
      kind: "doc_sync",
      senderId: deps.getPeer().id,
      contentHash: h,
      pageId: activePageId,
      document: cleanDoc
    });
  };

  const notifyPeerHello = (peer: CollabPeerInfo) => {
    if (session?.isOpen()) void session.sendEncrypted({ kind: "hello", peer });
  };

  return {
    startHosting,
    completeHostHandshake,
    startJoining,
    generateGuestReply,
    pushCurrentCanvas: broadcastCurrentDoc,
    sendPointer,
    clearPointer,
    disconnect,
    onLocalDocChange,
    notifyPeerHello,
    closeOnUnmount: () => { session?.close(); session = null; }
  };
}
