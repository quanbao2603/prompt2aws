/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over a shared
 * `TransportPort` (`HttpTransport` on Web, lazy `TauriTransport` on Desktop).
 */

import { createAiApi, type AiApiPort } from "./aiApi";
import {
  downloadBlob,
  downloadBlobArtifact,
  downloadTextFile,
  triggerArtifactDownload
} from "./artifactDownload";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import { createDocumentApi, type DocumentApiPort } from "./documentApi";
import { createGovernanceApi, type GovernanceApiPort } from "./governanceApi";
import { ApiClientError, HttpTransport } from "./httpTransport";
import { subscribeSseEvents, type SseSubscriptionOptions } from "./sseClient";
import {
  isTauriRuntime,
  type TransportPort,
  type TransportRequestInit
} from "./transport";
import type { SseEnvelope } from "./types";
import {
  createWorkbenchApi,
  type RunDiscoveryPreviewOptions,
  type WorkbenchApiPort
} from "./workbenchApi";

export {
  ApiClientError,
  downloadBlob,
  downloadBlobArtifact,
  downloadTextFile,
  isTauriRuntime,
  triggerArtifactDownload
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
    createWorkbenchApi(t),
    createGovernanceApi(t),
    {
      subscribeEvents: (onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) =>
        subscribeSseEvents(t, onEvent, options)
    }
  );
} as unknown as { new (baseUrl?: string, sessionToken?: string): LocalCanvasApiPort };
