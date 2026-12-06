/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over a shared
 * `TransportPort` (`HttpTransport` on Web, lazy `TauriTransport` on Desktop).
 */

import {
  createAiApi,
  type AiApiPort,
  type AskAiQuestionOptions,
  type GenerateAiArchitectureOptions,
  type ProposeAiEditOptions
} from "./aiApi";
import { downloadBlob, downloadTextFile, triggerArtifactDownload } from "./artifactDownload";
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
import type {
  AddElementRequest,
  AiProposalDto,
  ArchitectureDocument,
  AutoLayoutRequest,
  DriftSyncApplyRequest,
  ExportFormat,
  IacTargetFormat,
  LayoutPatchRequestPayload,
  MoveNodeParentRequest,
  PricingWhatIfOverride,
  ResolvedTheme,
  SampleId,
  SaveSessionModelInput,
  SseEnvelope,
  TestSessionModelInput,
  ThemePreset,
  TopologyPatchRequestPayload
} from "./types";
import {
  createWorkbenchApi,
  type RunDiscoveryPreviewOptions,
  type WorkbenchApiPort
} from "./workbenchApi";

export { ApiClientError, downloadBlob, downloadTextFile, isTauriRuntime, triggerArtifactDownload };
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
    if (!pending) {
      pending = import("./tauriTransport").then((m) => new m.TauriTransport());
    }
    return pending;
  };
  return {
    requestJson<T>(path: string, init?: TransportRequestInit): Promise<T> {
      return load().then((t) => t.requestJson<T>(path, init));
    },
    fetchIconDataUrl(assetPath: string): Promise<string | null> {
      return load().then((t) => t.fetchIconDataUrl(assetPath));
    },
    invalidateIcons(): void {
      if (pending) {
        void pending.then((t) => t.invalidateIcons?.());
      }
    },
    subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) {
      let unsub: (() => void) | undefined;
      let cancelled = false;
      void load().then((t) => {
        if (!cancelled) {
          unsub = t.subscribeEvents?.(onEvent, options);
        }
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
  GovernanceApiPort;

export class LocalCanvasApiClient implements LocalCanvasApiPort {
  private readonly transport: TransportPort;
  private readonly docs: ReturnType<typeof createDocumentApi>;
  private readonly catalog: CatalogApiPort;
  private readonly ai: AiApiPort;
  private readonly workbench: WorkbenchApiPort;
  private readonly governance: GovernanceApiPort;

  constructor(baseUrl = "", sessionToken?: string) {
    this.transport =
      !baseUrl && !sessionToken && isTauriRuntime()
        ? createLazyTauriTransport()
        : new HttpTransport(baseUrl, sessionToken);
    this.docs = createDocumentApi(this.transport);
    this.catalog = createCatalogApi(this.transport);
    this.ai = createAiApi(this.transport);
    this.workbench = createWorkbenchApi(this.transport);
    this.governance = createGovernanceApi(this.transport);
  }

  getHealth() {
    return this.docs.getHealth();
  }

  listDocuments() {
    return this.docs.listDocuments();
  }

  getDocument(docId: string) {
    return this.docs.getDocument(docId);
  }

  saveDocument(doc: ArchitectureDocument, expectedDocumentRevision: number | null, summary?: string) {
    return this.docs.saveDocument(doc, expectedDocumentRevision, summary);
  }

  createFromSample(sampleId: SampleId, options?: { documentId?: string; title?: string }) {
    return this.docs.createFromSample(sampleId, options);
  }

  resetSample(docId: string) {
    return this.docs.resetSample(docId);
  }

  saveCopy(docId: string) {
    return this.docs.saveCopy(docId);
  }

  importYaml(
    content: string,
    options?: { format?: "yaml" | "json"; save?: boolean; documentIdOverride?: string }
  ) {
    return this.docs.importYaml(content, options);
  }

  importDrawio(xml: string, options?: { documentId?: string; pageName?: string }) {
    return this.docs.importDrawio(xml, options);
  }

  getLayout(docId: string, pageId?: string) {
    return this.docs.getLayout(docId, pageId);
  }

  addPage(docId: string, expectedRevision: number, name: string, direction?: string) {
    return this.docs.addPage(docId, expectedRevision, name, direction);
  }

  renamePage(docId: string, pageId: string, expectedRevision: number, name: string) {
    return this.docs.renamePage(docId, pageId, expectedRevision, name);
  }

  deletePage(docId: string, pageId: string, expectedRevision: number, approved?: boolean) {
    return this.docs.deletePage(docId, pageId, expectedRevision, approved);
  }

  applyLayoutPatch(docId: string, payload: LayoutPatchRequestPayload) {
    return this.docs.applyLayoutPatch(docId, payload);
  }

  applyTopologyPatch(docId: string, payload: TopologyPatchRequestPayload) {
    return this.docs.applyTopologyPatch(docId, payload);
  }

  addElementAtomic(docId: string, payload: AddElementRequest) {
    return this.docs.addElementAtomic(docId, payload);
  }

  moveNodeParentAtomic(docId: string, payload: MoveNodeParentRequest) {
    return this.docs.moveNodeParentAtomic(docId, payload);
  }

  autoLayoutAtomic(docId: string, payload: AutoLayoutRequest) {
    return this.docs.autoLayoutAtomic(docId, payload);
  }

  listVersions(docId: string) {
    return this.docs.listVersions(docId);
  }

  restoreVersion(docId: string, versionId: string, expectedRevision: number) {
    return this.docs.restoreVersion(docId, versionId, expectedRevision);
  }

  exportArtifact(
    docId: string,
    format: ExportFormat,
    options?: {
      theme?: ThemePreset | ResolvedTheme;
      scale?: number;
      strictAws?: boolean;
      pageId?: string;
    }
  ) {
    return this.docs.exportArtifact(docId, format, options);
  }

  searchCatalog(q: string, limit = 30) {
    return this.catalog.searchCatalog(q, limit);
  }

  getCatalogMetadata() {
    return this.catalog.getCatalogMetadata();
  }

  syncCatalog() {
    return this.catalog.syncCatalog();
  }

  fetchIconDataUrl(assetPath: string) {
    return this.catalog.fetchIconDataUrl(assetPath);
  }

  proposeAiEdit(
    docId: string,
    prompt: string,
    provider = "mock",
    model?: string,
    opts?: ProposeAiEditOptions
  ) {
    return this.ai.proposeAiEdit(docId, prompt, provider, model, opts);
  }

  generateAiArchitecture(prompt: string, options?: GenerateAiArchitectureOptions) {
    return this.ai.generateAiArchitecture(prompt, options);
  }

  askAiQuestion(docId: string, question: string, opts?: AskAiQuestionOptions) {
    return this.ai.askAiQuestion(docId, question, opts);
  }

  commitAiProposal(docId: string, proposal: AiProposalDto) {
    return this.ai.commitAiProposal(docId, proposal);
  }

  listSessionModels() {
    return this.ai.listSessionModels();
  }

  saveSessionModel(input: SaveSessionModelInput) {
    return this.ai.saveSessionModel(input);
  }

  deleteSessionModel(id: string) {
    return this.ai.deleteSessionModel(id);
  }

  testSessionModel(input: TestSessionModelInput) {
    return this.ai.testSessionModel(input);
  }

  listChatMessages(docId: string, limit?: number) {
    return this.ai.listChatMessages(docId, limit);
  }

  clearChatMessages(docId: string) {
    return this.ai.clearChatMessages(docId);
  }

  getTerraformBundle(docId: string) {
    return this.workbench.getTerraformBundle(docId);
  }

  getIacBundle(docId: string, format?: IacTargetFormat) {
    return this.workbench.getIacBundle(docId, format);
  }

  getPricingReport(docId: string, options?: { region?: string; pageId?: string }) {
    return this.workbench.getPricingReport(docId, options);
  }

  estimatePricingWhatIf(
    docId: string,
    payload: { region?: string; page_id?: string; overrides: Record<string, PricingWhatIfOverride> }
  ) {
    return this.workbench.estimatePricingWhatIf(docId, payload);
  }

  runSimulation(
    docId: string,
    config: { seed?: number; initial_requests?: number; max_events?: number }
  ) {
    return this.workbench.runSimulation(docId, config);
  }

  getDiscoveryTargets() {
    return this.workbench.getDiscoveryTargets();
  }

  runDiscoveryPreview(options: RunDiscoveryPreviewOptions) {
    return this.workbench.runDiscoveryPreview(options);
  }

  getReview(docId: string, options?: { budget?: number; strict?: boolean }) {
    return this.governance.getReview(docId, options);
  }

  previewFindingAutofix(
    docId: string,
    findingId: string,
    options?: { monthly_budget_usd?: number; page_id?: string }
  ) {
    return this.governance.previewFindingAutofix(docId, findingId, options);
  }

  validateIac(docId: string, files?: Record<string, string>) {
    return this.governance.validateIac(docId, files);
  }

  compareDrift(
    docId: string,
    req: { source_kind: string; source_id?: string; content: string; policy?: string }
  ) {
    return this.governance.compareDrift(docId, req);
  }

  listWorkspaceIacFiles() {
    return this.governance.listWorkspaceIacFiles();
  }

  compareDriftPath(
    docId: string,
    req: { rel_path: string; source_kind?: string; policy?: string }
  ) {
    return this.governance.compareDriftPath(docId, req);
  }

  applyDriftSync(docId: string, payload: DriftSyncApplyRequest) {
    return this.governance.applyDriftSync(docId, payload);
  }

  subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) {
    return subscribeSseEvents(this.transport, onEvent, options);
  }
}
