/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over a shared
 * `TransportPort` (`HttpTransport` on Web, lazy `TauriTransport` on Desktop).
 */

import { createAiApi, type AiApiPort } from "./aiApi";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import { createDocumentApi, type DocumentApiPort } from "./documentApi";
import type { GovernanceApiPort } from "./governanceApi";
import { ApiClientError, HttpTransport } from "./httpTransport";
import { subscribeSseEvents, type SseSubscriptionOptions } from "./sseClient";
import {
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  isTauriRuntime,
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

function createLazyGovernanceApi(t: TransportPort): GovernanceApiPort {
  let pending: Promise<GovernanceApiPort> | null = null;
  const load = () => (pending ??= import("./governanceApi").then((m) => m.createGovernanceApi(t)));
  return {
    getReview: (docId, options) => load().then((g) => g.getReview(docId, options)),
    previewFindingAutofix: (docId, findingId, options) =>
      load().then((g) => g.previewFindingAutofix(docId, findingId, options)),
    validateIac: (docId, files) => load().then((g) => g.validateIac(docId, files)),
    compareDrift: (docId, req) => load().then((g) => g.compareDrift(docId, req)),
    listWorkspaceIacFiles: () => load().then((g) => g.listWorkspaceIacFiles()),
    compareDriftPath: (docId, req) => load().then((g) => g.compareDriftPath(docId, req)),
    applyDriftSync: (docId, payload) => load().then((g) => g.applyDriftSync(docId, payload)),
    importIacPreview: (req) => load().then((g) => g.importIacPreview(req))
  };
}

function createLazyWorkbenchApi(t: TransportPort): WorkbenchApiPort {
  let pending: Promise<WorkbenchApiPort> | null = null;
  const load = () => (pending ??= import("./workbenchApi").then((m) => m.createWorkbenchApi(t)));
  return {
    getIacBundle: (docId, format) => load().then((w) => w.getIacBundle(docId, format)),
    getTerraformBundle: (docId) => load().then((w) => w.getTerraformBundle(docId)),
    getPricingReport: (docId, options) => load().then((w) => w.getPricingReport(docId, options)),
    estimatePricingWhatIf: (docId, payload) => load().then((w) => w.estimatePricingWhatIf(docId, payload)),
    runSimulation: (docId, config) => load().then((w) => w.runSimulation(docId, config)),
    getDiscoveryTargets: () => load().then((w) => w.getDiscoveryTargets()),
    runDiscoveryPreview: (options) => load().then((w) => w.runDiscoveryPreview(options)),
    listMcpProposals: (docId) => load().then((w) => w.listMcpProposals(docId)),
    previewMcpProposal: (docId, proposalId) => load().then((w) => w.previewMcpProposal(docId, proposalId)),
    decideMcpProposal: (docId, proposalId, payload) => load().then((w) => w.decideMcpProposal(docId, proposalId, payload))
  };
}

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
    createDocumentApi(t),
    createCatalogApi(t),
    createAiApi(t),
    createLazyWorkbenchApi(t),
    createLazyGovernanceApi(t),
    {
      subscribeEvents: (onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) =>
        subscribeSseEvents(t, onEvent, options)
    }
  );
} as unknown as { new (baseUrl?: string, sessionToken?: string): LocalCanvasApiPort };
