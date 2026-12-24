import { describe, expect, it, vi } from "vitest";

import type { ArchitectureDocument } from "../api/types";
import {
  decodeInviteCode,
  decodeReplyCode,
  decryptJson,
  encodeInviteCode,
  encodeReplyCode,
  encryptJson,
  exportKeyB64,
  generateGuestIdentity,
  generateRoomKey,
  hashDocContent,
  importKeyB64,
  randomPeerId
} from "./p2pCrypto";
import { P2pCollabSession, type CollabWireMessage } from "./p2pCollab";

describe("p2pCrypto E2EE primitives", () => {
  it("encrypts and decrypts JSON with AES-256-GCM and rejects tampered or wrong-key payloads", async () => {
    const key = await generateRoomKey();
    const keyB64 = await exportKeyB64(key);
    expect(keyB64.length).toBeGreaterThan(30);

    const cipher = await encryptJson(key, { kind: "hello", value: "secret-arch" });
    const dec = await decryptJson<{ kind: string; value: string }>(key, cipher);
    expect(dec).toEqual({ kind: "hello", value: "secret-arch" });

    const key2 = await importKeyB64(keyB64);
    expect(await decryptJson(key2, cipher)).toEqual({ kind: "hello", value: "secret-arch" });

    // Tampered ciphertext must fail AEAD verification
    const parsed = JSON.parse(cipher) as { v: number; iv: string; ct: string };
    const tampered = JSON.stringify({
      ...parsed,
      ct: parsed.ct.slice(0, -2) + (parsed.ct.endsWith("AA") ? "BB" : "AA")
    });
    await expect(decryptJson(key, tampered)).rejects.toThrow();

    // Wrong key must fail
    const wrongKey = await generateRoomKey();
    await expect(decryptJson(wrongKey, cipher)).rejects.toThrow();
  });

  it("round-trips invite and reply codes and rejects malformed inputs", () => {
    const peer = generateGuestIdentity();
    expect(peer.name).toMatch(/^Guest \d{4}$/);
    expect(hashDocContent).toBeDefined();

    const invite = encodeInviteCode({ k: "abc", s: "v=0", p: peer });
    expect(decodeInviteCode(invite)).toEqual({ k: "abc", s: "v=0", p: peer });
    expect(() => decodeInviteCode("bad-prefix")).toThrow();

    const reply = encodeReplyCode({ s: "v=0-answer", p: peer });
    expect(decodeReplyCode(reply)).toEqual({ s: "v=0-answer", p: peer });
    expect(() => decodeReplyCode("p2a-offer-v1.bad")).toThrow();
  });

  it("produces stable content hashes independent of local doc id and revision", () => {
    const base: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 3,
      meta: { id: "doc_a", title: "Collab Arch" },
      pages: [{ id: "p1", name: "Main", topology: { containers: [], nodes: [], edges: [], annotations: [] } }]
    };
    const copy: ArchitectureDocument = {
      ...base,
      document_revision: 99,
      meta: { id: "collab_12345678", title: "Collab Arch" }
    };
    expect(hashDocContent(base)).toBe(hashDocContent(copy));
  });
});

class FakeDataChannel extends EventTarget {
  readyState: RTCDataChannelState = "connecting";
  peer: FakeDataChannel | null = null;
  send = vi.fn((data: string) => {
    if (this.peer && this.peer.readyState === "open") {
      this.peer.dispatchEvent(new MessageEvent("message", { data }));
    }
  });
  openPair() {
    this.readyState = "open";
    this.dispatchEvent(new Event("open"));
  }
  close() {
    this.readyState = "closed";
    this.dispatchEvent(new Event("close"));
  }
}

class FakePeerConnection extends EventTarget {
  iceGatheringState: RTCIceGatheringState = "complete";
  connectionState: RTCPeerConnectionState = "new";
  localDescription: { type: string; sdp: string } | null = null;
  remoteDescription: { type: string; sdp: string } | null = null;
  channel: FakeDataChannel | null = null;
  onRemoteAnswer: ((sdp: string) => void) | null = null;

  createDataChannel() {
    this.channel = new FakeDataChannel();
    return this.channel;
  }
  async createOffer() {
    return { type: "offer", sdp: "v=0-offer" };
  }
  async setLocalDescription(desc: { type: string; sdp: string }) {
    this.localDescription = desc;
  }
  async setRemoteDescription(desc: { type: "offer" | "answer"; sdp: string }) {
    this.remoteDescription = desc;
    if (desc.type === "offer") {
      // Guest receives host's data channel later via datachannel event
    } else if (desc.type === "answer") {
      this.onRemoteAnswer?.(desc.sdp);
    }
  }
  async createAnswer() {
    return { type: "answer", sdp: "v=0-answer" };
  }
  addEventListener(type: string, cb: EventListenerOrEventListenerObject) {
    super.addEventListener(type, cb);
  }
  close() {
    this.connectionState = "closed";
    this.channel?.close();
  }
}

describe("P2pCollabSession WebRTC handshake and encrypted transport", () => {
  it("completes Host <-> Guest handshake, delivers encrypted messages, and chunks large document syncs", async () => {
    const hostPc = new FakePeerConnection();
    const guestPc = new FakePeerConnection();
    const hostEvents: CollabWireMessage[] = [];
    const guestEvents: CollabWireMessage[] = [];

    hostPc.onRemoteAnswer = () => {
      if (hostPc.channel && guestPc.channel) {
        hostPc.channel.peer = guestPc.channel;
        guestPc.channel.peer = hostPc.channel;
        hostPc.channel.openPair();
        guestPc.channel.openPair();
      }
    };

    const host = new P2pCollabSession({
      peerConnectionFactory: () => hostPc as unknown as RTCPeerConnection,
      callbacks: { onMessage: (m) => hostEvents.push(m) }
    });
    const guest = new P2pCollabSession({
      peerConnectionFactory: () => {
        guestPc.channel = new FakeDataChannel();
        queueMicrotask(() => {
          if (guestPc.channel) {
            const ev = new Event("datachannel") as Event & { channel: FakeDataChannel };
            ev.channel = guestPc.channel;
            guestPc.dispatchEvent(ev);
          }
        });
        return guestPc as unknown as RTCPeerConnection;
      },
      callbacks: { onMessage: (m) => guestEvents.push(m) }
    });

    const hostPeer = { id: randomPeerId(), name: "Host Alice", color: "#818cf8" };
    const guestPeer = { id: randomPeerId(), name: "Guest Bob", color: "#34d399" };

    const inviteCode = await host.startHost(hostPeer);
    const replyCode = await guest.joinWithInvite(inviteCode, guestPeer);
    await host.acceptReply(replyCode);

    expect(host.isOpen()).toBe(true);
    expect(guest.isOpen()).toBe(true);

    await host.sendEncrypted({ kind: "hello", peer: hostPeer });
    await guest.sendEncrypted({ kind: "hello", peer: guestPeer });
    await guest.sendEncrypted({ kind: "cursor", peerId: guestPeer.id, pageId: "page_main", x: 120, y: 240, active: true });

    // Large (> 24 KiB) document must be split into encrypted chunks and reassembled seamlessly
    const bigDoc: ArchitectureDocument = {
      schema_version: 2,
      document_revision: 1,
      meta: { id: "shared_canvas", title: "Large Canvas" },
      pages: [{
        id: "page_main",
        name: "Main",
        topology: {
          containers: [],
          nodes: Array.from({ length: 120 }, (_, i) => ({
            id: `n_${i}`,
            kind: "aws_service",
            label: `Service Node ${i} with metadata ${"x".repeat(140)}`
          })),
          edges: [],
          annotations: []
        }
      }]
    };
    const bigHash = hashDocContent(bigDoc);
    await host.sendEncrypted({ kind: "doc_sync", senderId: hostPeer.id, contentHash: bigHash, pageId: "page_main", document: bigDoc });

    await vi.waitFor(() => {
      expect(guestEvents.some((e) => e.kind === "doc_sync")).toBe(true);
      expect(guestEvents.some((e) => e.kind === "hello" && e.peer.id === hostPeer.id)).toBe(true);
      expect(hostEvents.some((e) => e.kind === "hello" && e.peer.id === guestPeer.id)).toBe(true);
      expect(hostEvents.some((e) => e.kind === "cursor")).toBe(true);
    });
    const synced = guestEvents.find((e) => e.kind === "doc_sync");
    expect(synced?.kind).toBe("doc_sync");
    if (synced?.kind === "doc_sync") {
      expect(synced.contentHash).toBe(bigHash);
      expect(synced.document.pages[0].topology.nodes.length).toBe(120);
    }

    host.close();
    guest.close();
    expect(host.isOpen()).toBe(false);
  });
});
