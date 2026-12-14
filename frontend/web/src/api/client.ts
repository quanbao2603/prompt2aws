/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over the shared
 * loopback HTTP `TransportPort`.
 */

import type { AiApiPort } from "./aiApi";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import type { DocumentApiPort } from "./documentApi";
import { createDocumentReadApi } from "./documentReadApi";
import type { DocumentWriteApiPort } from "./documentWriteApi";
import type { GovernanceApiPort } from "./governanceApi";
import { ApiClientError, HttpTransport } from "./httpTransport";
import { createMcpReadApi, type McpReadApiPort, type McpTokenStatusDto } from "./mcpReadApi";
import {
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  type SseSubscriptionOptions,
  type TransportPort
} from "./transport";
import type { SseEnvelope } from "./types";
import type {
  RunDiscoveryPreviewOptions,
  WorkbenchApiPort
} from "./workbenchApi";

export {
  ApiClientError,
  isAlreadyDecidedProposalError,
  isRevisionConflictError
};
export type {
  AiApiPort,
  CatalogApiPort,
  DocumentApiPort,
  GovernanceApiPort,
  IconLoaderPort,
  McpReadApiPort,
  McpTokenStatusDto,
  RunDiscoveryPreviewOptions,
  TransportPort,
  WorkbenchApiPort
};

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
    "proposeAiEdit", "generateAiArchitecture", "askAiQuestion", "distillSpec", "commitAiProposal",
    "listSessionModels", "saveSessionModel", "deleteSessionModel", "testSessionModel",
    "getSessionByokStatus", "setSessionByok", "deleteSessionByok",
    "listChatMessages", "clearChatMessages"
  ]);

const createLazyGovernanceApi = (t: TransportPort): GovernanceApiPort =>
  lazyPort(() => import("./governanceApi").then((m) => m.createGovernanceApi(t)), [
    "getReview", "previewFindingAutofix", "validateIac", "compareDrift",
    "listWorkspaceIacFiles", "compareDriftPath", "applyDriftSync", "previewDriftToDiagram",
    "listWorkspaceWaivers", "createWorkspaceWaiver", "updateWorkspaceWaiver", "deleteWorkspaceWaiver",
    "importIacPreview"
  ]);

const createLazyWorkbenchApi = (t: TransportPort): Omit<WorkbenchApiPort, "listMcpProposals"> =>
  lazyPort(() => import("./workbenchApi").then((m) => m.createWorkbenchApi(t)), [
    "getIacBundle", "getTerraformBundle", "downloadIacBundleZip", "getPricingReport", "estimatePricingWhatIf",
    "runSimulation", "getDiscoveryTargets", "runDiscoveryPreview",
    "previewMcpProposal", "decideMcpProposal"
  ]);

export type LocalCanvasApiPort = DocumentApiPort &
  CatalogApiPort &
  AiApiPort &
  WorkbenchApiPort &
  McpReadApiPort &
  GovernanceApiPort & {
    subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions): () => void;
  };

export type LocalCanvasApiClient = LocalCanvasApiPort;

export const LocalCanvasApiClient = function (
  this: LocalCanvasApiPort,
  baseUrl = "",
  sessionToken?: string
) {
  const t = new HttpTransport(baseUrl, sessionToken);
  Object.assign(
    this,
    createDocumentReadApi(t),
    createLazyDocWriteApi(t),
    createCatalogApi(t),
    createLazyAiApi(t),
    createLazyWorkbenchApi(t),
    createMcpReadApi(t),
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
