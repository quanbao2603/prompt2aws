import React, { useEffect } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import type { CollabRemoteCursor } from "../../collab/p2pCollab";
import { useCollabSession, type CollabDocSlice } from "../../hooks/useCollabSession";
import { CollabPopover } from "./CollabPopover";

export interface CollabCanvasBridge {
  connected: boolean;
  remoteCursors: readonly CollabRemoteCursor[];
  sendPointer?: (x: number, y: number) => void;
  clearPointer?: () => void;
}

export interface CollabRuntimeHostProps {
  open: boolean;
  api: Pick<LocalCanvasApiPort, "saveDocument">;
  doc: CollabDocSlice;
  refreshAll: (preferredDocId?: string) => Promise<void>;
  showInfo: (msg: string) => void;
  showError: (err: unknown) => void;
  onClose: () => void;
  onBridgeUpdate: (bridge: CollabCanvasBridge) => void;
}

const noopPointer = () => undefined;

export const CollabRuntimeHost: React.FC<CollabRuntimeHostProps> = ({
  open,
  api,
  doc,
  refreshAll,
  showInfo,
  showError,
  onClose,
  onBridgeUpdate
}) => {
  const session = useCollabSession({ api, doc, refreshAll, showInfo, showError });

  useEffect(() => {
    onBridgeUpdate({
      connected: session.connected,
      remoteCursors: session.remoteCursors,
      sendPointer: session.sendPointer,
      clearPointer: session.clearPointer
    });
  }, [onBridgeUpdate, session.connected, session.remoteCursors, session.sendPointer, session.clearPointer]);

  useEffect(() => {
    return () => {
      onBridgeUpdate({
        connected: false,
        remoteCursors: [],
        sendPointer: noopPointer,
        clearPointer: noopPointer
      });
    };
  }, [onBridgeUpdate]);

  return <CollabPopover open={open} session={session} onClose={onClose} />;
};
