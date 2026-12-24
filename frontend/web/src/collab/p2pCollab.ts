import type { ArchitectureDocument } from "../api/types";
import {
  decodeInviteCode,
  decodeReplyCode,
  decryptJson,
  encodeInviteCode,
  encodeReplyCode,
  encryptJson,
  exportKeyB64,
  generateRoomKey,
  importKeyB64,
  type CollabPeerInfo
} from "./p2pCrypto";

export type CollabStatus = "idle" | "hosting" | "joining" | "connected";

import type { CollabRemoteCursor } from "../canvas/canvasStateTypes";
export type { CollabRemoteCursor };

export type CollabWireMessage =
  | { kind: "hello"; peer: CollabPeerInfo }
  | { kind: "cursor"; peerId: string; peerName?: string; peerColor?: string; pageId: string; x: number; y: number; active: boolean }
  | { kind: "doc_sync"; senderId: string; contentHash: string; pageId: string; document: ArchitectureDocument }
  | { kind: "bye"; peerId: string };

export interface CollabSessionCallbacks {
  onStateChange?: (connected: boolean) => void;
  onPeerChange?: (peer: CollabPeerInfo | null) => void;
  onMessage?: (message: CollabWireMessage) => void;
  onError?: (error: Error) => void;
}

interface ChunkFrame {
  t: "c";
  m: string;
  i: number;
  n: number;
  d: string;
}

interface ChunkAssembly {
  parts: string[];
  received: number;
  totalLen: number;
  updatedAt: number;
}

const ICE_SERVERS: RTCIceServer[] = [
  { urls: ["stun:stun.l.google.com:19302", "stun:stun1.l.google.com:19302"] }
];
const MAX_CHUNK_CHARS = 11000;
const MAX_FRAMES = 220;
const MAX_ASSEMBLED_CHARS = 3_000_000;
const MAX_ASSEMBLIES = 8;

function isChunkFrame(v: unknown): v is ChunkFrame {
  if (!v || typeof v !== "object") return false;
  const f = v as Record<string, unknown>;
  return (
    f.t === "c" &&
    typeof f.m === "string" &&
    typeof f.i === "number" &&
    typeof f.n === "number" &&
    typeof f.d === "string"
  );
}

function waitForIceGathering(pc: RTCPeerConnection, timeoutMs = 3000): Promise<void> {
  if (pc.iceGatheringState === "complete") return Promise.resolve();
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      window.clearTimeout(timer);
      pc.removeEventListener("icegatheringstatechange", onChange);
      resolve();
    };
    const onChange = () => {
      if (pc.iceGatheringState === "complete") finish();
    };
    const timer = window.setTimeout(finish, timeoutMs);
    pc.addEventListener("icegatheringstatechange", onChange);
  });
}

export interface P2pCollabSessionOptions {
  peerConnectionFactory?: () => RTCPeerConnection;
  callbacks?: CollabSessionCallbacks;
}

export class P2pCollabSession {
  private readonly factory: () => RTCPeerConnection;
  private readonly callbacks: CollabSessionCallbacks;
  private pc: RTCPeerConnection | null = null;
  private channel: RTCDataChannel | null = null;
  private roomKey: CryptoKey | null = null;
  private localPeer: CollabPeerInfo | null = null;
  private readonly assemblies = new Map<string, ChunkAssembly>();
  private msgCounter = 0;
  private closed = false;

  constructor(opts: P2pCollabSessionOptions = {}) {
    this.factory = opts.peerConnectionFactory ?? (() => new RTCPeerConnection({ iceServers: ICE_SERVERS }));
    this.callbacks = opts.callbacks ?? {};
  }

  isOpen(): boolean {
    return this.channel !== null && this.channel.readyState === "open";
  }

  private attachChannel(ch: RTCDataChannel) {
    this.channel = ch;
    const handleOpen = () => {
      if (this.closed) return;
      this.callbacks.onStateChange?.(true);
    };
    const handleClose = () => {
      if (this.closed) return;
      this.callbacks.onStateChange?.(false);
    };
    const handleMessage = (ev: MessageEvent) => {
      const data = typeof ev.data === "string" ? ev.data : "";
      if (data) void this.handleIncomingRaw(data);
    };
    ch.addEventListener("open", handleOpen);
    ch.addEventListener("close", handleClose);
    ch.addEventListener("message", handleMessage);
    if (ch.readyState === "open") handleOpen();
  }

  private attachPc(pc: RTCPeerConnection) {
    pc.addEventListener("connectionstatechange", () => {
      if (this.closed) return;
      const s = pc.connectionState;
      if (s === "failed") {
        this.callbacks.onError?.(new Error("P2P connection failed (check NAT/firewall or exchange codes again)."));
        this.callbacks.onStateChange?.(false);
      } else if (s === "disconnected" || s === "closed") {
        this.callbacks.onStateChange?.(false);
      }
    });
  }

  async startHost(localPeer: CollabPeerInfo): Promise<string> {
    this.close();
    this.closed = false;
    this.localPeer = localPeer;
    const key = await generateRoomKey();
    this.roomKey = key;
    const keyB64 = await exportKeyB64(key);

    const pc = this.factory();
    this.pc = pc;
    this.attachPc(pc);
    const dc = pc.createDataChannel("p2a-collab", { ordered: true });
    this.attachChannel(dc);

    const offer = await pc.createOffer();
    await pc.setLocalDescription(offer);
    await waitForIceGathering(pc);
    const sdp = pc.localDescription?.sdp ?? "";
    return encodeInviteCode({ k: keyB64, s: sdp, p: localPeer });
  }

  async acceptReply(replyCode: string): Promise<CollabPeerInfo> {
    const pc = this.pc;
    if (!pc || !this.localPeer) {
      throw new Error("No active host session");
    }
    const { s, p } = decodeReplyCode(replyCode);
    await pc.setRemoteDescription({ type: "answer", sdp: s });
    this.callbacks.onPeerChange?.(p);
    return p;
  }

  async joinWithInvite(inviteCode: string, localPeer: CollabPeerInfo): Promise<string> {
    this.close();
    this.closed = false;
    this.localPeer = localPeer;
    const { k, s, p } = decodeInviteCode(inviteCode);
    this.roomKey = await importKeyB64(k);

    const pc = this.factory();
    this.pc = pc;
    this.attachPc(pc);
    pc.addEventListener("datachannel", (ev) => {
      this.attachChannel(ev.channel);
    });

    await pc.setRemoteDescription({ type: "offer", sdp: s });
    const answer = await pc.createAnswer();
    await pc.setLocalDescription(answer);
    await waitForIceGathering(pc);
    this.callbacks.onPeerChange?.(p);
    return encodeReplyCode({ s: pc.localDescription?.sdp ?? "", p: localPeer });
  }

  async sendEncrypted(msg: CollabWireMessage): Promise<void> {
    const ch = this.channel;
    const key = this.roomKey;
    if (!ch || ch.readyState !== "open" || !key) return;
    const cipher = await encryptJson(key, msg);
    if (cipher.length <= MAX_CHUNK_CHARS) {
      ch.send(cipher);
      return;
    }
    this.msgCounter += 1;
    const msgId = `m${this.msgCounter}`;
    const total = Math.ceil(cipher.length / MAX_CHUNK_CHARS);
    if (total > MAX_FRAMES) {
      throw new Error("Payload too large to transmit P2P");
    }
    for (let i = 0; i < total; i += 1) {
      const frame: ChunkFrame = {
        t: "c",
        m: msgId,
        i,
        n: total,
        d: cipher.slice(i * MAX_CHUNK_CHARS, (i + 1) * MAX_CHUNK_CHARS)
      };
      ch.send(JSON.stringify(frame));
    }
  }

  private async handleIncomingRaw(raw: string): Promise<void> {
    const key = this.roomKey;
    if (!key || this.closed) return;
    let cipher = raw;
    if (raw.startsWith('{"t":"c"')) {
      try {
        const frame = JSON.parse(raw) as unknown;
        if (!isChunkFrame(frame) || frame.n < 1 || frame.n > MAX_FRAMES || frame.i < 0 || frame.i >= frame.n) {
          return;
        }
        const now = Date.now();
        let asm = this.assemblies.get(frame.m);
        if (!asm) {
          if (this.assemblies.size >= MAX_ASSEMBLIES) {
            const oldestKey = this.assemblies.keys().next().value;
            if (typeof oldestKey === "string") this.assemblies.delete(oldestKey);
          }
          asm = { parts: new Array<string>(frame.n).fill(""), received: 0, totalLen: 0, updatedAt: now };
          this.assemblies.set(frame.m, asm);
        }
        if (!asm.parts[frame.i]) {
          asm.parts[frame.i] = frame.d;
          asm.received += 1;
          asm.totalLen += frame.d.length;
          asm.updatedAt = now;
        }
        if (asm.totalLen > MAX_ASSEMBLED_CHARS) {
          this.assemblies.delete(frame.m);
          return;
        }
        if (asm.received < frame.n) return;
        this.assemblies.delete(frame.m);
        cipher = asm.parts.join("");
      } catch {
        return;
      }
    }
    try {
      const msg = await decryptJson<CollabWireMessage>(key, cipher);
      if (!msg || typeof msg !== "object" || typeof msg.kind !== "string") return;
      if (this.closed) return;
      this.callbacks.onMessage?.(msg);
    } catch (err) {
      this.callbacks.onError?.(err instanceof Error ? err : new Error("Decrypt failed"));
    }
  }

  close(): void {
    this.closed = true;
    this.roomKey = null;
    this.assemblies.clear();
    if (this.channel) {
      try {
        this.channel.close();
      } catch {
        // ignore
      }
      this.channel = null;
    }
    if (this.pc) {
      try {
        this.pc.close();
      } catch {
        // ignore
      }
      this.pc = null;
    }
    this.localPeer = null;
    this.callbacks.onStateChange?.(false);
  }
}
