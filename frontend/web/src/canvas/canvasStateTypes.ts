/**
 * Shared canvas, hook, and shell UI state types (pure type-only leaf module).
 * Breaks hook <-> component and hook <-> hook runtime module cycles with zero runtime JS.
 */

import type {
  AiImageAttachment,
  ArchitectureDocument,
  DocumentSummary,
  LayoutResult,
  LongSpecMode,
  SandboxServiceKind,
  SseEnvelope
} from "../api/types";
import type { DeepLinkLocation } from "./docHelpers";

export interface SelectedElement {
  type: "node" | "container" | "edge" | "annotation";
  id: string;
}

export interface LatestDocSnapshot {
  docId: string;
  revision: number;
  topoFp: string;
  fullFp: string;
  pageId: string;
  doc: ArchitectureDocument | null;
  layout: LayoutResult | null;
}

export interface CommitDocOptions {
  selectDoc?: boolean;
  pageId?: string;
  fit?: boolean;
  clearSelection?: boolean;
  summary?: DocumentSummary | null;
  pushHistory?: boolean;
  skipUrlSync?: boolean;
}

export type CommitDocFn = (
  docId: string,
  doc: ArchitectureDocument,
  rev: number,
  nextTopoFp: string,
  nextFullFp: string,
  nextLayout: LayoutResult | null,
  opts?: CommitDocOptions
) => void;

export type WorkspaceSessionEvent =
  | { type: "sse"; envelope: SseEnvelope }
  | { type: "sse_status"; connected: boolean }
  | { type: "hash_change"; link: DeepLinkLocation }
  | { type: "online" }
  | { type: "doc_loading" };

export type WorkspaceSessionListener = (event: WorkspaceSessionEvent) => void;

export type AiMode = "ask" | "patch" | "generate";

export interface RunAiProposalInput {
  mode: AiMode;
  prompt: string;
  provider: string;
  model?: string;
  modelProfileId?: string;
  pageId?: string | null;
  title?: string;
  specMode?: LongSpecMode;
  maxPages?: number;
  requestId?: string;
  image?: AiImageAttachment | null;
}

export type ConflictSource =
  | "ai_commit"
  | "canvas_mutation"
  | "mcp_commit"
  | "version_restore"
  | "page_mutation";

export interface ConflictContext {
  source: ConflictSource;
  docId: string;
  expectedRevision?: number;
  serverMessage: string;
  code: string;
  retryAiInput?: RunAiProposalInput;
  imageLostOnRetry?: boolean;
}

export type CaptureConflictInput = Omit<ConflictContext, "code" | "serverMessage"> & {
  serverMessage?: string;
};

export type CaptureConflictFn = (err: unknown, ctx: CaptureConflictInput) => boolean;

export interface CanvasPreviewPageOption {
  id: string;
  name: string;
}

export interface CanvasPreviewOverlay {
  active: boolean;
  title?: string;
  summary?: string;
  approveLabel?: string;
  busy?: boolean;
  previewPages?: CanvasPreviewPageOption[];
  activePreviewPageId?: string;
  onSelectPreviewPage?: (pageId: string) => void;
  onApprove?: () => void;
  onDiscard?: () => void;
  leftInset?: number;
  rightInset?: number;
}

export interface IacImportPreviewState {
  filename: string;
  content: string;
  kind: "terraform" | "terraform_json" | "cloudformation" | "ambiguous";
  candidates?: string[];
  reason?: string;
  response?: import("../api/types").IacImportPreviewResponse;
}

export type LeftDockPanel = "ai" | "catalog" | "outline" | null;

export type NodeDisplayMode = "icon" | "card";

export interface CanvasEdgeTrafficMetric {
  speedSec: number;
  packetCount: 0 | 1 | 2;
  severity: "ok" | "slow" | "error" | "dead";
}

export interface CanvasPlaybackOverlayState {
  active: boolean;
  playing: boolean;
  chaosMode: boolean;
  killedNodeIds: ReadonlySet<string>;
  unreachableNodeIds?: ReadonlySet<string>;
  edgeMetrics: ReadonlyMap<string, CanvasEdgeTrafficMetric>;
  onToggleKillNode?: (nodeId: string) => void;
}

export interface CanvasMinistackNodeBadge {
  status: "deployed" | "already_exists" | "failed" | "unsupported";
  resourceName: string;
  serviceKind?: string;
}

export interface CollabRemoteCursor {
  peerId: string;
  name: string;
  color: string;
  pageId: string;
  x: number;
  y: number;
  updatedAt: number;
}

export interface CollabCanvasBridge {
  connected: boolean;
  remoteCursors: readonly CollabRemoteCursor[];
  sendPointer?: (x: number, y: number) => void;
  clearPointer?: () => void;
}

export interface MiniStackConsoleTarget {
  nodeId: string;
  label: string;
  serviceKind: SandboxServiceKind;
  resourceName: string;
}

export type TourRevealTarget =
  | "dock-panels"
  | "dock-panels-annotations"
  | "dock-tools"
  | "header-projects"
  | "header-tools"
  | "header-export"
  | null;
