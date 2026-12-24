import React, { Suspense, lazy } from "react";

import type { LocalCanvasApiPort } from "../../api/client";
import type { ArchitectureDocument } from "../../api/types";
import type {
  CanvasMinistackNodeBadge,
  CanvasPlaybackOverlayState
} from "../canvas/canvasContext";
import type { MiniStackConsoleTarget } from "../ministack/consoleSchemas";

const ArchitectureSpecModal = lazy(() =>
  import("./ArchitectureSpecModal").then((m) => ({ default: m.ArchitectureSpecModal }))
);
const MermaidImportModal = lazy(() =>
  import("./MermaidImportModal").then((m) => ({ default: m.MermaidImportModal }))
);
const CanvasPlaybackBar = lazy(() =>
  import("../canvas/overlays/CanvasPlaybackBar").then((m) => ({ default: m.CanvasPlaybackBar }))
);
const MiniStackSandboxDrawer = lazy(() =>
  import("../ministack/MiniStackSandboxDrawer").then((m) => ({
    default: m.MiniStackSandboxDrawer
  }))
);
const MiniStackConsoleModal = lazy(() =>
  import("../ministack/MiniStackConsoleModal").then((m) => ({
    default: m.MiniStackConsoleModal
  }))
);

export interface CanvasFeatureOverlaysProps {
  api: LocalCanvasApiPort;
  docId: string;
  docTitle: string;
  activePageId: string;
  document: ArchitectureDocument | null;
  revision: number;
  documents: ReadonlyArray<{ id: string }>;
  specModalOpen: boolean;
  onCloseSpecModal: () => void;
  mermaidModalOpen: boolean;
  onCloseMermaidModal: () => void;
  isBlankActiveDoc: boolean;
  onMermaidSaved: (savedId: string) => Promise<void>;
  onNotice: (msg: string) => void;
  onError: (msg: string) => void;
  playbackOpen: boolean;
  onPlaybackOverlayChange: (state: CanvasPlaybackOverlayState | null) => void;
  onClosePlayback: () => void;
  ministackOpen: boolean;
  onCloseMinistack: () => void;
  ministackEndpoint: string;
  ministackRegion: string;
  onMinistackConfigChange: (endpoint: string, region: string) => void;
  onMinistackBadgesChange: (badges: ReadonlyMap<string, CanvasMinistackNodeBadge> | null) => void;
  onOpenConsoleForTarget: (target: MiniStackConsoleTarget) => void;
  ministackConsoleTarget: MiniStackConsoleTarget | null;
  onCloseConsole: () => void;
}

export const CanvasFeatureOverlays: React.FC<CanvasFeatureOverlaysProps> = (props) => (
  <Suspense fallback={null}>
    {props.specModalOpen && props.docId ? (
      <ArchitectureSpecModal
        open={props.specModalOpen}
        api={props.api}
        docId={props.docId}
        docTitle={props.docTitle}
        pageId={props.activePageId}
        onClose={props.onCloseSpecModal}
      />
    ) : null}

    {props.mermaidModalOpen ? (
      <MermaidImportModal
        open={props.mermaidModalOpen}
        api={props.api}
        activeDocId={props.docId}
        activeDocTitle={props.docTitle}
        activeDocRevision={props.revision}
        isBlankActiveDoc={props.isBlankActiveDoc}
        hasDocWithId={(id) => props.documents.some((d) => d.id === id)}
        onSaved={props.onMermaidSaved}
        onNotice={props.onNotice}
        onError={props.onError}
        onClose={props.onCloseMermaidModal}
      />
    ) : null}

    {props.playbackOpen && props.docId ? (
      <CanvasPlaybackBar
        open={props.playbackOpen}
        api={props.api}
        docId={props.docId}
        activePageId={props.activePageId}
        document={props.document}
        onOverlayChange={props.onPlaybackOverlayChange}
        onClose={props.onClosePlayback}
      />
    ) : null}

    {props.ministackOpen && props.docId ? (
      <MiniStackSandboxDrawer
        docId={props.docId}
        activePageId={props.activePageId}
        endpoint={props.ministackEndpoint}
        region={props.ministackRegion}
        api={props.api}
        onConfigChange={props.onMinistackConfigChange}
        onBadgesChange={props.onMinistackBadgesChange}
        onOpenConsole={props.onOpenConsoleForTarget}
        onClose={props.onCloseMinistack}
      />
    ) : null}

    {props.ministackConsoleTarget ? (
      <MiniStackConsoleModal
        target={props.ministackConsoleTarget}
        endpoint={props.ministackEndpoint}
        region={props.ministackRegion}
        api={props.api}
        onClose={props.onCloseConsole}
      />
    ) : null}
  </Suspense>
);
