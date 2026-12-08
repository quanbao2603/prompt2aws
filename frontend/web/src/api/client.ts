/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over a shared
 * `TransportPort` (`HttpTransport` on Web, lazy `TauriTransport` on Desktop).
 */

import type { AiApiPort } from "./aiApi";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import type { DocumentApiPort } from "./documentApi";
import { createDocumentReadApi } from "./documentReadApi";
import type { DocumentWriteApiPort } from "./documentWriteApi";
import type { GovernanceApiPort } from "./governanceApi";
import { ApiClientError, HttpTransport } from "./httpTransport";
import {
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  isTauriRuntime,
  type SseSubscriptionOptions,
  type TransportPort,
  type TransportRequestInit
} from "./transport";
import type { SseEnvelope } from "./types";
import type {
  RunDiscoveryPreviewOptions,
  WorkbenchApiPort
} from "./workbenchApi";

export {
  ApiClientError,
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  isTauriRuntime
};
export type {
  AiApiPort,
  CatalogApiPort,
  DocumentApiPort,
  GovernanceApiPort,
  IconLoaderPort,
  RunDiscoveryPreviewOptions,
  TransportPort,
  WorkbenchApiPort
};

function createLazyTauriTransport(): TransportPort {
  let pending: Promise<TransportPort> | null = null;
  const load = (): Promise<TransportPort> => {
    if (!pending) pending = import("./tauriTransport").then((m) => new m.TauriTransport());
    return pending;
  };
  return {
    requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
      return load().then((t) => t.requestJson<T>(path, init));
    },
    requestArrayBuffer(path: string, init?: TransportRequestInit): Promise<ArrayBuffer> {
      return load().then((t) => {
        if (!t.requestArrayBuffer) {
          throw new ApiClientError(
            501,
            "DESKTOP_IPC_UNSUPPORTED",
            "Binary IPC transport is not available"
          );
        }
        return t.requestArrayBuffer(path, init);
      });
    },
    fetchIconDataUrl(assetPath: string): Promise<string | null> {
      return load().then((t) => t.fetchIconDataUrl(assetPath));
    },
    invalidateIcons(): void {
      if (pending) void pending.then((t) => t.invalidateIcons?.());
    },
    subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) {
      let unsub: (() => void) | undefined;
      let cancelled = false;
      void load().then((t) => {
        if (!cancelled) unsub = t.subscribeEvents?.(onEvent, options);
      });
      return () => {
        cancelled = true;
        unsub?.();
      };
    }
  };
}

function lazyPort<T extends object>(loadOnce: () => Promise<T>, keys: ReadonlyArray<keyof T>): T {
  let pending: Promise<T> | null = null;
  const load = () => (pending ??= loadOnce());
  const out = {} as T;
  for (const k of keys) {
    out[k] = ((...args: unknown[]) =>
      load().then((m) => (m[k] as (...a: unknown[]) => unknown)(...args))) as T[typeof k];
  }
  return out;
}

const createLazyDocWriteApi = (t: TransportPort): DocumentWriteApiPort =>
  lazyPort(() => import("./documentWriteApi").then((m) => m.createDocumentWriteApi(t)), [
    "saveDocument", "createFromSample", "saveCopy", "requestDeleteApproval", "deleteDocument",
    "importYaml", "importDrawio", "addPage", "renamePage", "deletePage",
    "applyLayoutPatch", "applyTopologyPatch", "addElementAtomic", "moveNodeParentAtomic",
    "autoLayoutAtomic", "duplicateElementsAtomic", "getVersionDiff", "restoreVersion", "undoDocument", "redoDocument", "exportArtifact", "exportBundle"
  ]);

const createLazyAiApi = (t: TransportPort): AiApiPort =>
  lazyPort(() => import("./aiApi").then((m) => m.createAiApi(t)), [
    "proposeAiEdit", "generateAiArchitecture", "askAiQuestion", "commitAiProposal",
    "listSessionModels", "saveSessionModel", "deleteSessionModel", "testSessionModel",
    "getSessionByokStatus", "setSessionByok", "deleteSessionByok",
    "listChatMessages", "clearChatMessages"
  ]);

const createLazyGovernanceApi = (t: TransportPort): GovernanceApiPort =>
  lazyPort(() => import("./governanceApi").then((m) => m.createGovernanceApi(t)), [
    "getReview", "previewFindingAutofix", "validateIac", "compareDrift",
    "listWorkspaceIacFiles", "compareDriftPath", "applyDriftSync", "importIacPreview"
  ]);

const createLazyWorkbenchApi = (t: TransportPort): WorkbenchApiPort =>
  lazyPort(() => import("./workbenchApi").then((m) => m.createWorkbenchApi(t)), [
    "getIacBundle", "getTerraformBundle", "getPricingReport", "estimatePricingWhatIf",
    "runSimulation", "getDiscoveryTargets", "runDiscoveryPreview",
    "listMcpProposals", "previewMcpProposal", "decideMcpProposal"
  ]);

export type LocalCanvasApiPort = DocumentApiPort &
  CatalogApiPort &
  AiApiPort &
  WorkbenchApiPort &
  GovernanceApiPort & {
    subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions): () => void;
  };

export type LocalCanvasApiClient = LocalCanvasApiPort;

export const LocalCanvasApiClient = function (
  this: LocalCanvasApiPort,
  baseUrl = "",
  sessionToken?: string
) {
  const t =
    !baseUrl && !sessionToken && isTauriRuntime()
      ? createLazyTauriTransport()
      : new HttpTransport(baseUrl, sessionToken);
  Object.assign(
    this,
    createDocumentReadApi(t),
    createLazyDocWriteApi(t),
    createCatalogApi(t),
    createLazyAiApi(t),
    createLazyWorkbenchApi(t),
    createLazyGovernanceApi(t),
    {
      subscribeEvents: (onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) => {
        let unsub: (() => void) | undefined;
        let cancelled = false;
        void import("./sseClient").then((m) => {
          if (!cancelled) unsub = m.subscribeSseEvents(t, onEvent, options);
        });
        return () => {
          cancelled = true;
          unsub?.();
        };
      }
    }
  );
} as unknown as { new (baseUrl?: string, sessionToken?: string): LocalCanvasApiPort };
