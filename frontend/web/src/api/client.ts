/**
 * Thin facade composing all narrow domain API ports (`DocumentApiPort`, `CatalogApiPort`,
 * `AiApiPort`, `WorkbenchApiPort`, `GovernanceApiPort`, `IconLoaderPort`) over a shared
 * RAM-only `HttpTransport` and reconnecting SSE stream.
 */

import { createAiApi, type AiApiPort, type GenerateAiArchitectureOptions, type ProposeAiEditOptions } from "./aiApi";
import { downloadBlob, downloadTextFile, triggerArtifactDownload } from "./artifactDownload";
import { createCatalogApi, type CatalogApiPort, type IconLoaderPort } from "./catalogApi";
import { createDocumentApi, type DocumentApiPort } from "./documentApi";
import { createGovernanceApi, type GovernanceApiPort } from "./governanceApi";
import { ApiClientError, HttpTransport } from "./httpTransport";
import { subscribeSseEvents, type SseSubscriptionOptions } from "./sseClient";
import type {
  AddElementRequest,
  AiProposalDto,
  ArchitectureDocument,
  AutoLayoutRequest,
  ExportFormat,
  IacTargetFormat,
  LayoutPatchRequestPayload,
  ResolvedTheme,
  SampleId,
  SaveSessionModelInput,
  SseEnvelope,
  TestSessionModelInput,
  ThemePreset,
  TopologyPatchRequestPayload
} from "./types";
import { createWorkbenchApi, type WorkbenchApiPort } from "./workbenchApi";

export { ApiClientError, downloadBlob, downloadTextFile, triggerArtifactDownload };
export type {
  AiApiPort,
  CatalogApiPort,
  DocumentApiPort,
  GovernanceApiPort,
  IconLoaderPort,
  WorkbenchApiPort
};

export type LocalCanvasApiPort = DocumentApiPort &
  CatalogApiPort &
  AiApiPort &
  WorkbenchApiPort &
  GovernanceApiPort;

export class LocalCanvasApiClient implements LocalCanvasApiPort {
  private readonly transport: HttpTransport;
  private readonly docs: ReturnType<typeof createDocumentApi>;
  private readonly catalog: CatalogApiPort;
  private readonly ai: AiApiPort;
  private readonly workbench: WorkbenchApiPort;
  private readonly governance: GovernanceApiPort;

  constructor(baseUrl = "", sessionToken?: string) {
    this.transport = new HttpTransport(baseUrl, sessionToken);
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

  getLayout(docId: string) {
    return this.docs.getLayout(docId);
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
    options?: { theme?: ThemePreset | ResolvedTheme; scale?: number; strictAws?: boolean }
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

  getTerraformBundle(docId: string) {
    return this.workbench.getTerraformBundle(docId);
  }

  getIacBundle(docId: string, format?: IacTargetFormat) {
    return this.workbench.getIacBundle(docId, format);
  }

  getPricingReport(docId: string) {
    return this.workbench.getPricingReport(docId);
  }

  runSimulation(
    docId: string,
    config: { seed?: number; initial_requests?: number; max_events?: number }
  ) {
    return this.workbench.runSimulation(docId, config);
  }

  runDiscoveryPreview(options: {
    target?: "mock" | "ministack";
    region?: string;
    documentId?: string;
    mergeIntoDocumentId?: string;
  }) {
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

  subscribeEvents(onEvent: (envelope: SseEnvelope) => void, options?: SseSubscriptionOptions) {
    return subscribeSseEvents(this.transport, onEvent, options);
  }
}
