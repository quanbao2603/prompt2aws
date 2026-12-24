import type { ArchitectureDocument } from "../api/types";

export interface CollabPeerInfo {
  id: string;
  name: string;
  color: string;
}

export interface InvitePayload {
  k: string;
  s: string;
  p: CollabPeerInfo;
}

export interface ReplyPayload {
  s: string;
  p: CollabPeerInfo;
}

export const COLLAB_COLORS: readonly string[] = [
  "#818cf8",
  "#34d399",
  "#f59e0b",
  "#38bdf8",
  "#fb7185",
  "#a78bfa",
  "#2dd4bf",
  "#f97316"
];

const OFFER_PREFIX = "p2a-offer-v1.";
const ANSWER_PREFIX = "p2a-answer-v1.";
const MAX_CODE_BYTES = 32768;

export function bytesToB64Url(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function b64UrlToBuf(b64: string): Uint8Array<ArrayBuffer> {
  const clean = b64.replace(/-/g, "+").replace(/_/g, "/");
  const pad = clean.length % 4;
  const padded = pad === 0 ? clean : clean + "=".repeat(4 - pad);
  const bin = atob(padded);
  const buf = new ArrayBuffer(bin.length);
  const out = new Uint8Array(buf);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

export function b64UrlToBytes(b64: string): Uint8Array<ArrayBuffer> {
  return b64UrlToBuf(b64);
}

function utf8EncodeBuf(text: string): Uint8Array<ArrayBuffer> {
  const enc = new TextEncoder().encode(text);
  const buf = new ArrayBuffer(enc.length);
  const out = new Uint8Array(buf);
  out.set(enc);
  return out;
}

function utf8Decode(bytes: Uint8Array): string {
  return new TextDecoder().decode(bytes);
}

function randomBytesBuf(n: number): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(new ArrayBuffer(n));
  crypto.getRandomValues(out);
  return out;
}

function randomHex(byteLen: number): string {
  return Array.from(randomBytesBuf(byteLen), (b) => b.toString(16).padStart(2, "0")).join("");
}

export function randomPeerId(): string {
  return randomHex(8);
}

export function generateGuestIdentity(): CollabPeerInfo {
  const buf = new Uint32Array(1);
  crypto.getRandomValues(buf);
  const num = 1000 + (buf[0] % 9000);
  const colorIdx = randomBytesBuf(1)[0] % COLLAB_COLORS.length;
  return {
    id: randomPeerId(),
    name: `Guest ${num}`,
    color: COLLAB_COLORS[colorIdx]
  };
}

export async function generateRoomKey(): Promise<CryptoKey> {
  return crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt", "decrypt"]);
}

export async function exportKeyB64(key: CryptoKey): Promise<string> {
  const raw = await crypto.subtle.exportKey("raw", key);
  return bytesToB64Url(new Uint8Array(raw));
}

export async function importKeyB64(b64: string): Promise<CryptoKey> {
  const raw = b64UrlToBuf(b64);
  if (raw.length !== 32) {
    throw new Error("Invalid AES-256 room key length");
  }
  return crypto.subtle.importKey("raw", raw, { name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
}

export async function encryptJson(key: CryptoKey, payload: unknown): Promise<string> {
  const iv = randomBytesBuf(12);
  const plain = utf8EncodeBuf(JSON.stringify(payload));
  const cipher = await crypto.subtle.encrypt({ name: "AES-GCM", iv }, key, plain);
  return JSON.stringify({
    v: 1,
    iv: bytesToB64Url(iv),
    ct: bytesToB64Url(new Uint8Array(cipher))
  });
}

export async function decryptJson<T>(key: CryptoKey, raw: string): Promise<T> {
  if (raw.length > 3_000_000) {
    throw new Error("Encrypted payload exceeds size limit");
  }
  const parsed = JSON.parse(raw) as { v?: unknown; iv?: unknown; ct?: unknown };
  if (parsed.v !== 1 || typeof parsed.iv !== "string" || typeof parsed.ct !== "string") {
    throw new Error("Malformed encrypted envelope");
  }
  const iv = b64UrlToBuf(parsed.iv);
  const ct = b64UrlToBuf(parsed.ct);
  if (iv.length !== 12) {
    throw new Error("Invalid encryption IV");
  }
  const plain = await crypto.subtle.decrypt({ name: "AES-GCM", iv }, key, ct);
  return JSON.parse(utf8Decode(new Uint8Array(plain))) as T;
}

function isPeerInfo(v: unknown): v is CollabPeerInfo {
  if (!v || typeof v !== "object") return false;
  const p = v as Record<string, unknown>;
  return (
    typeof p.id === "string" && p.id.length >= 4 && p.id.length <= 64 &&
    typeof p.name === "string" && p.name.length >= 1 && p.name.length <= 48 &&
    typeof p.color === "string" && p.color.length >= 4 && p.color.length <= 32
  );
}

export function encodeInviteCode(payload: InvitePayload): string {
  return OFFER_PREFIX + bytesToB64Url(utf8EncodeBuf(JSON.stringify(payload)));
}

export function decodeInviteCode(raw: string): InvitePayload {
  const trimmed = raw.trim();
  if (trimmed.length > MAX_CODE_BYTES || !trimmed.startsWith(OFFER_PREFIX)) {
    throw new Error("Invalid invite code");
  }
  const body = trimmed.slice(OFFER_PREFIX.length);
  const parsed = JSON.parse(utf8Decode(b64UrlToBytes(body))) as Partial<InvitePayload>;
  if (typeof parsed.k !== "string" || typeof parsed.s !== "string" || !isPeerInfo(parsed.p)) {
    throw new Error("Malformed invite code");
  }
  return { k: parsed.k, s: parsed.s, p: parsed.p };
}

export function encodeReplyCode(payload: ReplyPayload): string {
  return ANSWER_PREFIX + bytesToB64Url(utf8EncodeBuf(JSON.stringify(payload)));
}

export function decodeReplyCode(raw: string): ReplyPayload {
  const trimmed = raw.trim();
  if (trimmed.length > MAX_CODE_BYTES || !trimmed.startsWith(ANSWER_PREFIX)) {
    throw new Error("Invalid reply code");
  }
  const body = trimmed.slice(ANSWER_PREFIX.length);
  const parsed = JSON.parse(utf8Decode(b64UrlToBytes(body))) as Partial<ReplyPayload>;
  if (typeof parsed.s !== "string" || !isPeerInfo(parsed.p)) {
    throw new Error("Malformed reply code");
  }
  return { s: parsed.s, p: parsed.p };
}

export function hashDocContent(doc: ArchitectureDocument): string {
  const payload = JSON.stringify({
    t: doc.meta.title,
    p: doc.pages
  });
  let h1 = 0x811c9dc5;
  let h2 = 0x9e3779b9;
  for (let i = 0; i < payload.length; i += 1) {
    const c = payload.charCodeAt(i);
    h1 = Math.imul(h1 ^ c, 0x01000193);
    h2 = Math.imul(h2 ^ c, 0x85ebca6b);
  }
  return `${(h1 >>> 0).toString(16)}-${(h2 >>> 0).toString(16)}-${payload.length}`;
}
