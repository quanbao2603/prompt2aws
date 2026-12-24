/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `McpReadApiPort`, `EventStreamPort`)
 * over injected `{ json, binary?, events, icons? }` transports (defaulting to a single shared
 * `HttpTransport` in the default composition path).
 */

import type { AiApiPort } from "./services/aiApi";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./services/catalogApi";
import type { DocumentApiPort, DocumentReadApiPort, DocumentWriteApiPort } from "./services/documentApi";
import { createDocumentReadApi } from "./services/documentReadApi";
import type {
  DriftSyncApiPort,
  GovernanceApiPort,
  GovernanceReviewApiPort,
  WorkspaceWaiverApiPort
} from "./services/governanceApi";
import { ApiClientError, createHttpTransports } from "./httpTransport";
import { createMcpReadApi, type McpReadApiPort, type McpTokenStatusDto } from "./services/mcpReadApi";
import type { SystemUpdateApiPort } from "./services/systemUpdateApi";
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
import type { RunDiscoveryPreviewOptions, WorkbenchApiPort } from "./services/workbenchApi";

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
  SystemUpdateApiPort &
  EventStreamPort & {
    isServerReady?(): Promise<boolean>;
  };

export type LocalCanvasApiClient = LocalCanvasApiPort & LocalCanvasDomainPortGetters;

type LazyPortKey = "documentWrite" | "ai" | "workbench" | "governance" | "systemUpdate";

type LazyMethodName =
  | keyof DocumentWriteApiPort
  | keyof AiApiPort
  | keyof WorkbenchApiPort
  | keyof GovernanceApiPort
  | keyof SystemUpdateApiPort;

// Compile-time-exhaustive dispatch table: each lazy method maps to exactly one code-split port,
// so calling any lazy method loads only its single domain chunk without sequential probe scanning.
const LAZY_METHOD_PORT_MAP: Record<LazyMethodName, LazyPortKey> = {
  // DocumentWriteApiPort
  saveDocument: "documentWrite",
  createFromSample: "documentWrite",
  saveCopy: "documentWrite",
  requestDeleteApproval: "documentWrite",
  deleteDocument: "documentWrite",
  importYaml: "documentWrite",
  importDrawio: "documentWrite",
  importMermaid: "documentWrite",
  generateArchitectureSpec: "documentWrite",
  addPage: "documentWrite",
  renamePage: "documentWrite",
  deletePage: "documentWrite",
  applyLayoutPatch: "documentWrite",
  applyTopologyPatch: "documentWrite",
  addElementAtomic: "documentWrite",
  moveNodeParentAtomic: "documentWrite",
  autoLayoutAtomic: "documentWrite",
  duplicateElementsAtomic: "documentWrite",
  getVersionDiff: "documentWrite",
  restoreVersion: "documentWrite",
  undoDocument: "documentWrite",
  redoDocument: "documentWrite",
  exportArtifact: "documentWrite",
  exportBundle: "documentWrite",
  // AiApiPort
  proposeAiEdit: "ai",
  generateAiArchitecture: "ai",
  askAiQuestion: "ai",
  distillSpec: "ai",
  commitAiProposal: "ai",
  listSessionModels: "ai",
  saveSessionModel: "ai",
  deleteSessionModel: "ai",
  testSessionModel: "ai",
  getSessionByokStatus: "ai",
  setSessionByok: "ai",
  deleteSessionByok: "ai",
  listChatMessages: "ai",
  clearChatMessages: "ai",
  // WorkbenchApiPort
  getTerraformBundle: "workbench",
  getIacBundle: "workbench",
  downloadIacBundleZip: "workbench",
  downloadCustomIacZip: "workbench",
  enhanceIacWithAi: "workbench",
  getPricingReport: "workbench",
  estimatePricingWhatIf: "workbench",
  getPricingCatalog: "workbench",
  estimatePricingLive: "workbench",
  syncOfficialPricing: "workbench",
  runSimulation: "workbench",
  getDiscoveryTargets: "workbench",
  runDiscoveryPreview: "workbench",
  testMinistackConnection: "workbench",
  planMinistackSandbox: "workbench",
  deployMinistackSandbox: "workbench",
  teardownMinistackSandbox: "workbench",
  simulateMinistackHybrid: "workbench",
  runMinistackConsole: "workbench",
  startAwsSso: "workbench",
  pollAwsSso: "workbench",
  listAwsSsoRoles: "workbench",
  assumeAwsSsoRole: "workbench",
  clearAwsSsoSession: "workbench",
  listMcpProposals: "workbench",
  previewMcpProposal: "workbench",
  decideMcpProposal: "workbench",
  // GovernanceApiPort
  getReview: "governance",
  listAwsWorkloads: "governance",
  reviewAwsLive: "governance",
  previewFindingAutofix: "governance",
  validateIac: "governance",
  compareDrift: "governance",
  compareDriftCloud: "governance",
  listWorkspaceIacFiles: "governance",
  readWorkspaceIacFile: "governance",
  compareDriftPath: "governance",
  applyDriftSync: "governance",
  previewDriftToDiagram: "governance",
  importIacPreview: "governance",
  listWorkspaceWaivers: "governance",
  createWorkspaceWaiver: "governance",
  updateWorkspaceWaiver: "governance",
  deleteWorkspaceWaiver: "governance",
  // SystemUpdateApiPort
  checkAppUpdate: "systemUpdate",
  applyAppUpdate: "systemUpdate",
  rollbackAppUpdate: "systemUpdate"
};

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
  lazyLoaders: Readonly<Record<LazyPortKey, () => Promise<object>>>
): LocalCanvasApiClient {
  const forwarders = new Map<string, (...args: unknown[]) => Promise<unknown>>();
  const getForwarder = (prop: string, portKey: LazyPortKey) => {
    let fn = forwarders.get(prop);
    if (!fn) {
      fn = async (...args: unknown[]) => {
        const port = await lazyLoaders[portKey]();
        const targetFn = Reflect.get(port, prop);
        if (typeof targetFn === "function") {
          return Reflect.apply(targetFn, port, args);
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
      const portKey = LAZY_METHOD_PORT_MAP[prop as LazyMethodName];
      if (portKey) return getForwarder(prop, portKey);
      return async () => {
        throw new TypeError(`Method "${prop}" is not defined on LocalCanvasApiClient.`);
      };
    },
    has(target, prop) {
      if (typeof prop === "string" && prop in LAZY_METHOD_PORT_MAP) return true;
      return Reflect.has(target, prop) || isVirtualMethodProp(target, prop);
    },
    getOwnPropertyDescriptor(target, prop) {
      const own = Reflect.getOwnPropertyDescriptor(target, prop);
      if (own) return own;
      if (typeof prop === "string") {
        const portKey = LAZY_METHOD_PORT_MAP[prop as LazyMethodName];
        if (portKey) {
          return { configurable: true, enumerable: false, writable: true, value: getForwarder(prop, portKey) };
        }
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
    import("./services/documentWriteApi").then((m) =>
      m.createDocumentWriteApi(transports.json, transports.binary)
    )
  );
  const getAiPort = memoizeAsync(() =>
    import("./services/aiApi").then((m) => m.createAiApi(transports.json))
  );
  const getWorkbenchPort = memoizeAsync(() =>
    import("./services/workbenchApi").then((m) =>
      m.createWorkbenchApi(transports.json, transports.binary)
    )
  );
  const getGovernancePort = memoizeAsync(() =>
    import("./services/governanceApi").then((m) => m.createGovernanceApi(transports.json))
  );
  const getSystemUpdatePort = memoizeAsync(() =>
    import("./services/systemUpdateApi").then((m) => m.createSystemUpdateApi(transports.json))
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
      isServerReady: () =>
        transports.json.isServerReady ? transports.json.isServerReady() : Promise.resolve(true),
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

  return wrapLazyPorts(base, {
    documentWrite: getDocumentWritePort,
    ai: getAiPort,
    workbench: getWorkbenchPort,
    governance: getGovernancePort,
    systemUpdate: getSystemUpdatePort
  });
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
