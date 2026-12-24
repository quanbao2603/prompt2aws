import React, { useEffect, useState } from "react";

import type { CollabRemoteCursor, CollabStatus } from "../../collab/p2pCollab";
import type { CollabPeerInfo } from "../../collab/p2pCrypto";
import { IcoCheck, IcoCopy, IcoUsers } from "../SvgIcon";

export interface CollabSessionSlice {
  localPeer: CollabPeerInfo;
  status: CollabStatus;
  role: "host" | "guest" | null;
  inviteCode: string;
  replyCode: string;
  remotePeer: CollabPeerInfo | null;
  remoteCursors: readonly CollabRemoteCursor[];
  syncState: "idle" | "syncing" | "synced";
  error: string | null;
  busy: boolean;
  ensurePeer?: () => Promise<void>;
  updateName: (name: string) => void;
  cycleColor: () => void;
  startHosting: () => Promise<void>;
  completeHostHandshake: (code: string) => Promise<void>;
  startJoining: () => void;
  generateGuestReply: (code: string) => Promise<void>;
  pushCurrentCanvas: () => Promise<void>;
  disconnect: () => void;
}

export interface CollabPopoverProps {
  open: boolean;
  session: CollabSessionSlice;
  onClose: () => void;
}

const copyText = async (text: string): Promise<boolean> => {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
};

export const CollabPopover: React.FC<CollabPopoverProps> = ({ open, session, onClose }) => {
  const {
    localPeer, status, role, inviteCode, replyCode, remotePeer, syncState, error, busy,
    updateName: onUpdateName, cycleColor: onCycleColor,
    startHosting: onStartHosting, completeHostHandshake: onCompleteHostHandshake,
    startJoining: onStartJoining, generateGuestReply: onGenerateGuestReply,
    pushCurrentCanvas: onSyncNow, disconnect: onDisconnect
  } = session;
  const [editing, setEditing] = useState(false);
  const [draftName, setDraftName] = useState(localPeer.name);
  const [inviteInput, setInviteInput] = useState("");
  const [copied, setCopied] = useState<"invite" | "reply" | null>(null);

  useEffect(() => {
    if (open && session.ensurePeer) void session.ensurePeer();
  }, [open, session.ensurePeer]);

  if (!open) return null;

  const commitName = () => {
    const next = draftName.trim();
    if (next) onUpdateName(next);
    setEditing(false);
  };

  const handleCopy = async (kind: "invite" | "reply", value: string) => {
    const ok = await copyText(value);
    if (ok) {
      setCopied(kind);
      window.setTimeout(() => setCopied((c) => (c === kind ? null : c)), 1800);
    }
  };

  return (
    <div
      role="dialog"
      aria-label="Realtime Collaboration"
      data-testid="collab-popover"
      onClick={(e) => e.stopPropagation()}
      className="p2a-collab-pop"
    >
      <div className="mb-2.5 flex items-center justify-between gap-2">
        <h3 className="text-[14px] font-bold leading-snug p2a-txt">Realtime Collaboration</h3>
        <button
          type="button"
          aria-label="Close collaboration panel"
          data-testid="collab-close-btn"
          onClick={onClose}
          className="p2a-close h-6 w-6 text-xs"
        >
          ×
        </button>
      </div>

      <div className="p2a-sec-hdr mb-1.5">YOUR NAME</div>
      {editing ? (
        <form
          onSubmit={(e) => { e.preventDefault(); commitName(); }}
          className="p2a-collab-name mb-3"
        >
          <input
            type="text"
            autoFocus
            maxLength={32}
            value={draftName}
            onChange={(e) => setDraftName(e.target.value)}
            aria-label="Your display name"
            data-testid="collab-name-input"
            onKeyDown={(e) => {
              if (e.key === "Escape") { setDraftName(localPeer.name); setEditing(false); }
            }}
            className="min-w-0 flex-1 bg-transparent p2a-txt text-[13px] font-semibold focus:outline-none"
          />
          <button
            type="submit"
            data-testid="collab-name-save"
            className="p2a-btn-emerald h-6 px-2 p2a-xs font-semibold"
          >
            Save
          </button>
        </form>
      ) : (
        <div data-testid="collab-name-row" className="p2a-collab-name mb-3">
          <button
            type="button"
            onClick={onCycleColor}
            title="Click to change your cursor color"
            aria-label="Change cursor color"
            data-testid="collab-color-btn"
            style={{ backgroundColor: localPeer.color }}
            className="h-3.5 w-3.5 shrink-0 rounded-full border border-white/30"
          />
          <span data-testid="collab-local-name" className="min-w-0 flex-1 truncate text-[13px] font-semibold p2a-txt">
            {localPeer.name}
          </span>
          <button
            type="button"
            data-testid="collab-edit-name-btn"
            onClick={() => { setDraftName(localPeer.name); setEditing(true); }}
            className="shrink-0 p2a-xs font-semibold p2a-muted p2a-hov hover:opacity-100"
          >
            edit
          </button>
        </div>
      )}

      {error ? (
        <div
          role="alert"
          data-testid="collab-error"
          className="mb-2.5 rounded-lg border border-rose-500/40 bg-rose-500/10 px-2.5 py-1.5 p2a-xs text-rose-300"
        >
          {error}
        </div>
      ) : null}

      {status === "idle" ? (
        <>
          <p className="mb-3 text-[12px] leading-relaxed p2a-sub">
            Share this diagram with others to design together in real-time. Everything is P2P and encrypted for your privacy.
          </p>
          <div className="flex flex-col gap-2">
            <button
              type="button"
              disabled={busy}
              data-testid="collab-start-btn"
              onClick={onStartHosting}
              className="p2a-collab-cta"
            >
              <IcoUsers className="h-4 w-4" />
              <span>Start Collaborating</span>
            </button>
            <button
              type="button"
              disabled={busy}
              data-testid="collab-join-btn"
              onClick={onStartJoining}
              className="p2a-collab-sec"
            >
              Join with Invite Code
            </button>
          </div>
        </>
      ) : null}

      {status === "hosting" && role === "host" ? (
        <div className="flex flex-col gap-2.5">
          <div>
            <div className="p2a-sec-hdr mb-1">STEP 1 · SEND INVITE CODE TO PEER</div>
            <textarea
              readOnly
              rows={3}
              value={inviteCode}
              data-testid="collab-invite-output"
              aria-label="Invite code"
              className="p2a-collab-code"
            />
            <button
              type="button"
              disabled={!inviteCode}
              data-testid="collab-copy-invite"
              onClick={() => void handleCopy("invite", inviteCode)}
              className="p2a-collab-sec mt-1.5"
            >
              {copied === "invite" ? <IcoCheck className="h-3.5 w-3.5 p2a-tok" /> : <IcoCopy className="h-3.5 w-3.5" />}
              <span>{copied === "invite" ? "Copied Invite Code" : "Copy Invite Code"}</span>
            </button>
          </div>
          <div>
            <div className="p2a-sec-hdr mb-1">STEP 2 · PASTE PEER'S REPLY CODE</div>
            <textarea
              rows={3}
              value={inviteInput}
              onChange={(e) => setInviteInput(e.target.value)}
              placeholder="p2a-answer-v1..."
              data-testid="collab-reply-input"
              aria-label="Reply code from peer"
              className="p2a-collab-code"
            />
            <button
              type="button"
              disabled={busy || !inviteInput.trim()}
              data-testid="collab-connect-btn"
              onClick={() => { onCompleteHostHandshake(inviteInput); setInviteInput(""); }}
              className="p2a-collab-cta mt-1.5"
            >
              Connect P2P
            </button>
          </div>
          <button type="button" data-testid="collab-cancel-btn" onClick={onDisconnect} className="p2a-collab-sec">
            Cancel
          </button>
        </div>
      ) : null}

      {status === "joining" && role === "guest" ? (
        <div className="flex flex-col gap-2.5">
          <div>
            <div className="p2a-sec-hdr mb-1">STEP 1 · PASTE HOST'S INVITE CODE</div>
            <textarea
              rows={3}
              value={inviteInput}
              onChange={(e) => setInviteInput(e.target.value)}
              placeholder="p2a-offer-v1..."
              data-testid="collab-invite-input"
              aria-label="Invite code from host"
              className="p2a-collab-code"
            />
            <button
              type="button"
              disabled={busy || !inviteInput.trim()}
              data-testid="collab-gen-reply-btn"
              onClick={() => void onGenerateGuestReply(inviteInput)}
              className="p2a-collab-cta mt-1.5"
            >
              Generate Reply Code
            </button>
          </div>
          {replyCode ? (
            <div>
              <div className="p2a-sec-hdr mb-1">STEP 2 · SEND THIS REPLY CODE BACK</div>
              <textarea
                readOnly
                rows={3}
                value={replyCode}
                data-testid="collab-reply-output"
                aria-label="Reply code to send back"
                className="p2a-collab-code"
              />
              <button
                type="button"
                data-testid="collab-copy-reply"
                onClick={() => void handleCopy("reply", replyCode)}
                className="p2a-collab-sec mt-1.5"
              >
                {copied === "reply" ? <IcoCheck className="h-3.5 w-3.5 p2a-tok" /> : <IcoCopy className="h-3.5 w-3.5" />}
                <span>{copied === "reply" ? "Copied Reply Code" : "Copy Reply Code"}</span>
              </button>
              <p className="mt-1.5 p2a-xs p2a-muted">
                Waiting for host to paste it. Cursor &amp; canvas sync starts automatically.
              </p>
            </div>
          ) : null}
          <button type="button" data-testid="collab-cancel-btn" onClick={onDisconnect} className="p2a-collab-sec">
            Cancel
          </button>
        </div>
      ) : null}

      {status === "connected" ? (
        <div className="flex flex-col gap-2.5">
          <div
            data-testid="collab-connected-badge"
            className="flex items-center gap-2 rounded-lg border border-emerald-500/35 bg-emerald-500/10 px-2.5 py-2 p2a-xs font-semibold text-emerald-300"
          >
            <span className="h-2 w-2 rounded-full bg-emerald-400" aria-hidden="true" />
            <span className="flex-1">
              Connected · E2EE P2P {remotePeer ? `with ${remotePeer.name}` : ""}
            </span>
            {syncState === "syncing" ? <span className="p2a-muted">syncing...</span> : null}
          </div>
          {remotePeer ? (
            <div className="flex items-center gap-2 rounded-lg border p2a-bdr px-2.5 py-1.5 p2a-xs">
              <span style={{ backgroundColor: remotePeer.color }} className="h-3 w-3 shrink-0 rounded-full" />
              <span className="min-w-0 flex-1 truncate font-semibold p2a-txt">{remotePeer.name}</span>
              <span className="p2a-muted">Live</span>
            </div>
          ) : null}
          <button type="button" data-testid="collab-sync-btn" onClick={onSyncNow} className="p2a-collab-sec">
            Push Canvas Sync Now
          </button>
          <button
            type="button"
            data-testid="collab-stop-btn"
            onClick={onDisconnect}
            className="p2a-collab-sec border-rose-500/40 text-rose-400 hover:bg-rose-500/10"
          >
            Stop Collaborating
          </button>
        </div>
      ) : null}

      <p className="mt-2.5 p2a-xs p2a-muted">
        Zero-server WebRTC DataChannel · AES-256-GCM E2EE
      </p>
    </div>
  );
};

export default CollabPopover;
