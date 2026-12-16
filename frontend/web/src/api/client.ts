/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `McpReadApiPort`, `EventStreamPort`)
 * over injected `{ json, binary?, events, icons? }` transports (defaulting to a single shared
 * `HttpTransport` in the default composition path).
 */

import type { AiApiPort } from "./aiApi";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import type { DocumentApiPort, DocumentReadApiPort, DocumentWriteApiPort } from "./documentApi";
import { createDocumentReadApi } from "./documentReadApi";
import type {
  DriftSyncApiPort,
  GovernanceApiPort,
  GovernanceReviewApiPort,
  WorkspaceWaiverApiPort
} from "./governanceApi";
import { ApiClientError, createHttpTransports } from "./httpTransport";
import { createMcpReadApi, type McpReadApiPort, type McpTokenStatusDto } from "./mcpReadApi";
import {
  isAlreadyDecidedProposalError,
  isRevisionConflictError,
  type BinaryTransportPort,
  type EventStreamPort,
  type IconTransportPort,
  type JsonTransportPort,
  type SseSessionBridge,
  type SseSubscriptionOptions,
  type TransportPort
} from "./transport";
import type { SseEnvelope } from "./types";
import type { RunDiscoveryPreviewOptions, WorkbenchApiPort } from "./workbenchApi";

export {
  ApiClientError,
  isAlreadyDecidedProposalError,
  isRevisionConflictError
};
export type {
  AiApiPort,
  BinaryTransportPort,
  CatalogApiPort,
  DocumentApiPort,
  DocumentReadApiPort,
  DocumentWriteApiPort,
  DriftSyncApiPort,
  EventStreamPort,
  GovernanceApiPort,
  GovernanceReviewApiPort,
  IconLoaderPort,
  IconTransportPort,
  JsonTransportPort,
  McpReadApiPort,
  McpTokenStatusDto,
  RunDiscoveryPreviewOptions,
  SseSessionBridge,
  TransportPort,
  WorkbenchApiPort,
  WorkspaceWaiverApiPort
};

export interface LocalCanvasTransports {
  json: JsonTransportPort;
  binary?: BinaryTransportPort;
  events: EventStreamPort;
  icons?: IconTransportPort;
}

export interface LocalCanvasDomainPortGetters {
  getDocumentPort(): Promise<DocumentApiPort>;
  getDocumentWritePort(): Promise<DocumentWriteApiPort>;
  getAiPort(): Promise<AiApiPort>;
  getGovernancePort(): Promise<GovernanceApiPort>;
  getWorkbenchPort(): Promise<WorkbenchApiPort>;
  getCatalogPort(): CatalogApiPort;
  getMcpReadPort(): McpReadApiPort;
  getEventStreamPort(): EventStreamPort;
}

export type LocalCanvasApiPort = DocumentApiPort &
  CatalogApiPort &
  AiApiPort &
  WorkbenchApiPort &
  McpReadApiPort &
  GovernanceApiPort &
  EventStreamPort;

export type LocalCanvasApiClient = LocalCanvasApiPort & LocalCanvasDomainPortGetters;

function memoizeAsync<T>(loadOnce: () => Promise<T>): () => Promise<T> {
  let pending: Promise<T> | null = null;
  return () => (pending ??= loadOnce());
}

const NON_METHOD_PROPS: ReadonlySet<string> = new Set([
  "then",
  "catch",
  "finally",
  "toJSON",
  "nodeType",
  "asymmetricMatch",
  "$$typeof"
]);

function wrapLazyPorts<TBase extends object>(
  base: TBase,
  lazyLoaders: ReadonlyArray<() => Promise<object>>
): LocalCanvasApiClient {
  const forwarders = new Map<string, (...args: unknown[]) => Promise<unknown>>();
  const getForwarder = (prop: string) => {
    let fn = forwarders.get(prop);
    if (!fn) {
      fn = async (...args: unknown[]) => {
        for (const load of lazyLoaders) {
          const port = await load();
          const targetFn = Reflect.get(port, prop);
          if (typeof targetFn === "function") {
            return Reflect.apply(targetFn, port, args);
          }
        }
        throw new TypeError(`Method "${prop}" is not defined on LocalCanvasApiClient.`);
      };
      forwarders.set(prop, fn);
    }
    return fn;
  };
  const isVirtualMethodProp = (target: TBase, prop: PropertyKey): prop is string =>
    typeof prop === "string" &&
    !(prop in target) &&
    !(prop in Object.prototype) &&
    !NON_METHOD_PROPS.has(prop);

  return new Proxy(base, {
    get(target, prop, receiver) {
      if (typeof prop !== "string" || prop in target || prop in Object.prototype) {
        return Reflect.get(target, prop, receiver);
      }
      if (NON_METHOD_PROPS.has(prop)) return undefined;
      return getForwarder(prop);
    },
    has(target, prop) {
      return Reflect.has(target, prop) || isVirtualMethodProp(target, prop);
    },
    getOwnPropertyDescriptor(target, prop) {
      const own = Reflect.getOwnPropertyDescriptor(target, prop);
      if (own) return own;
      if (isVirtualMethodProp(target, prop)) {
        return { configurable: true, enumerable: false, writable: true, value: getForwarder(prop) };
      }
      return undefined;
    }
  }) as unknown as LocalCanvasApiClient;
}

export function createLocalCanvasApiClient(
  transports: LocalCanvasTransports,
  prototype: object | null = LocalCanvasApiClient.prototype
): LocalCanvasApiClient {
  const docReadPort = createDocumentReadApi(transports.json);
  const iconPort: IconTransportPort = transports.icons ?? {
    fetchIconDataUrl: async () => null
  };
  const catalogPort = createCatalogApi(transports.json, iconPort);
  const mcpReadPort = createMcpReadApi(transports.json);
  const eventPort = transports.events;

  const getDocumentWritePort = memoizeAsync(() =>
    import("./documentWriteApi").then((m) =>
      m.createDocumentWriteApi(transports.json, transports.binary)
    )
  );
  const getAiPort = memoizeAsync(() =>
    import("./aiApi").then((m) => m.createAiApi(transports.json))
  );
  const getWorkbenchPort = memoizeAsync(() =>
    import("./workbenchApi").then((m) =>
      m.createWorkbenchApi(transports.json, transports.binary)
    )
  );
  const getGovernancePort = memoizeAsync(() =>
    import("./governanceApi").then((m) => m.createGovernanceApi(transports.json))
  );
  const getDocumentPort = memoizeAsync(async (): Promise<DocumentApiPort> => ({
    ...docReadPort,
    ...(await getDocumentWritePort())
  }));

  const base = Object.assign(
    Object.create(prototype) as object,
    docReadPort,
    catalogPort,
    mcpReadPort,
    {
      subscribeEvents: (
        onEvent: (envelope: SseEnvelope) => void,
        options?: SseSubscriptionOptions
      ) => eventPort.subscribeEvents(onEvent, options),
      getDocumentPort,
      getDocumentWritePort,
      getAiPort,
      getGovernancePort,
      getWorkbenchPort,
      getCatalogPort: () => catalogPort,
      getMcpReadPort: () => mcpReadPort,
      getEventStreamPort: () => eventPort
    }
  );

  // Check `lazy-mutations` ports first so canvas/AI actions never pull workbench chunks eagerly.
  return wrapLazyPorts(base, [
    getDocumentWritePort,
    getAiPort,
    getWorkbenchPort,
    getGovernancePort
  ]);
}

export const LocalCanvasApiClient = function (
  baseUrlOrTransports?: string | LocalCanvasTransports,
  sessionToken?: string
) {
  const transports: LocalCanvasTransports =
    typeof baseUrlOrTransports === "object" && baseUrlOrTransports !== null
      ? baseUrlOrTransports
      : createHttpTransports(baseUrlOrTransports, sessionToken);
  return createLocalCanvasApiClient(transports, LocalCanvasApiClient.prototype);
} as unknown as {
  new (transports: LocalCanvasTransports): LocalCanvasApiClient;
  new (baseUrl?: string, sessionToken?: string): LocalCanvasApiClient;
  readonly prototype: object;
};
