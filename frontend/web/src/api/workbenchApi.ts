/**
 * Workbench domain API port: Terraform HCL baseline, Pricing, Simulation, and Discovery.
 */

import {
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  docUrl,
  postJson,
  requireBinaryTransport,
  SIMULATION_TIMEOUT_MS,
  type BinaryTransportPort,
  type JsonTransportPort
} from "./transport";
import type {
  BudgetEstimateEvaluation,
  DiscoveryPreviewResponse,
  DiscoveryTargetName,
  DiscoveryTargetsResponse,
  IacTargetFormat,
  LivePricingRequest,
  LivePricingResponse,
  McpDecideRequestDto,
  McpDecideResponseDto,
  McpProposalListResponseDto,
  McpProposalPreviewDto,
  PricingCatalogMetadata,
  PricingReport,
  PricingSyncResult,
  PricingWhatIfOverride,
  SimulationRun,
  TerraformBundle,
  WorkloadPreset
} from "./types";

export interface RunDiscoveryPreviewOptions {
  target?: DiscoveryTargetName;
  region?: string;
  profile?: string;
  ministackEndpoint?: string;
  requestedServices?: string[];
  documentId?: string;
  mergeIntoDocumentId?: string;
}

export interface WorkbenchApiPort {
  getTerraformBundle(docId: string): Promise<TerraformBundle>;
  getIacBundle(docId: string, format?: IacTargetFormat): Promise<TerraformBundle>;
  downloadIacBundleZip(docId: string, format?: IacTargetFormat, pageId?: string): Promise<Blob>;
  getPricingReport(
    docId: string,
    options?: { region?: string; pageId?: string; budget?: number; workloadPreset?: WorkloadPreset }
  ): Promise<PricingReport>;
  estimatePricingWhatIf(
    docId: string,
    payload: { region?: string; page_id?: string; budget?: number; workload_preset?: WorkloadPreset; overrides: Record<string, PricingWhatIfOverride> }
  ): Promise<PricingReport>;
  getPricingCatalog?(): Promise<PricingCatalogMetadata>;
  estimatePricingLive?(docId: string, payload: LivePricingRequest): Promise<LivePricingResponse>;
  syncOfficialPricing?(payload?: { regions?: string[]; services?: string[]; document_id?: string; all?: boolean }): Promise<PricingSyncResult>;
  runSimulation(
    docId: string,
    config: { seed?: number; initial_requests?: number; max_events?: number }
  ): Promise<SimulationRun>;
  getDiscoveryTargets(): Promise<DiscoveryTargetsResponse>;
  runDiscoveryPreview(options: RunDiscoveryPreviewOptions): Promise<DiscoveryPreviewResponse>;
  listMcpProposals(docId: string | null): Promise<McpProposalListResponseDto>;
  previewMcpProposal(docId: string | null, proposalId: string): Promise<McpProposalPreviewDto>;
  decideMcpProposal(
    docId: string | null,
    proposalId: string,
    payload: McpDecideRequestDto
  ): Promise<McpDecideResponseDto>;
}

export function createWorkbenchApi(
  transport: JsonTransportPort & Partial<BinaryTransportPort>,
  binary?: BinaryTransportPort
): WorkbenchApiPort {
  const getIacBundle = async (
    docId: string,
    format: IacTargetFormat = "terraform"
  ): Promise<TerraformBundle> => {
    const qs = format && format !== "terraform" ? `?format=${encodeURIComponent(format)}` : "";
    const body = await transport.requestJson<{ bundle: TerraformBundle }>(
      docUrl(docId, `/workbench/terraform${qs}`)
    );
    return body.bundle;
  };

  const mcpPath = (docId: string | null, sub = "") =>
    docId ? docUrl(docId, `/mcp-proposals${sub}`) : `/api/v1/mcp-proposals${sub}`;

  const withEval = (b: { pricing: PricingReport; budget_evaluation?: BudgetEstimateEvaluation }): PricingReport =>
    b.budget_evaluation ? { ...b.pricing, budget_evaluation: b.budget_evaluation } : b.pricing;

  return {
    getIacBundle,
    getTerraformBundle: (docId) => getIacBundle(docId, "terraform"),
    async downloadIacBundleZip(docId, format = "terraform", pageId) {
      const bin = requireBinaryTransport(transport, binary, "ZIP download requires binary transport support.");
      const qs = new URLSearchParams();
      if (format && format !== "terraform") qs.set("format", format);
      if (pageId) qs.set("page_id", pageId);
      const buf = await bin.requestArrayBuffer(docUrl(docId, `/iac/bundle.zip${qs.toString() ? `?${qs}` : ""}`), { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return new Blob([buf], { type: "application/zip" });
    },
    async getPricingReport(docId, options) {
      const qs = new URLSearchParams();
      if (options?.region) qs.set("region", options.region);
      if (options?.pageId) qs.set("page_id", options.pageId);
      if (options?.budget !== undefined && Number.isFinite(options.budget) && options.budget >= 0) qs.set("budget", String(options.budget));
      if (options?.workloadPreset) qs.set("workload_preset", options.workloadPreset);
      return withEval(await transport.requestJson(docUrl(docId, `/workbench/pricing${qs.toString() ? `?${qs}` : ""}`)));
    },
    estimatePricingWhatIf: async (docId, payload) =>
      withEval(await postJson(transport, docUrl(docId, "/workbench/pricing"), payload, { timeoutMs: CRUD_TIMEOUT_MS })),
    async getPricingCatalog() {
      const res = await transport.requestJson<{ catalog: PricingCatalogMetadata }>("/api/v1/pricing/catalog", { timeoutMs: CRUD_TIMEOUT_MS });
      return res.catalog;
    },
    async estimatePricingLive(docId, payload) {
      const b = await postJson<LivePricingResponse>(transport, docUrl(docId, "/workbench/pricing/live"), payload, { timeoutMs: DISCOVERY_TIMEOUT_MS });
      const pricing = b.budget_evaluation ? { ...b.pricing, budget_evaluation: b.budget_evaluation } : b.pricing;
      return { ...b, pricing };
    },
    async syncOfficialPricing(payload) {
      const b = await postJson<{ sync: PricingSyncResult }>(transport, "/api/v1/pricing/sync", payload ?? {}, { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return b.sync;
    },
    runSimulation: async (docId, config) =>
      (await postJson<{ simulation: SimulationRun }>(transport, docUrl(docId, "/workbench/simulate"), config, { timeoutMs: SIMULATION_TIMEOUT_MS })).simulation,
    getDiscoveryTargets: () => transport.requestJson<DiscoveryTargetsResponse>("/api/v1/discovery/targets", { timeoutMs: CRUD_TIMEOUT_MS }),
    runDiscoveryPreview(options) {
      const requested = options.requestedServices?.map((s) => s.trim()).filter(Boolean);
      return postJson<DiscoveryPreviewResponse>(transport, "/api/v1/discovery/preview", {
        target: options.target ?? "mock", region: options.region ?? "us-east-1",
        ...(options.profile ? { profile: options.profile } : {}),
        ...(options.ministackEndpoint ? { ministack_endpoint: options.ministackEndpoint } : {}),
        ...(requested?.length ? { requested_services: requested } : {}),
        document_id: options.documentId, merge_into_document_id: options.mergeIntoDocumentId
      }, { timeoutMs: DISCOVERY_TIMEOUT_MS });
    },
    listMcpProposals: (docId) => transport.requestJson<McpProposalListResponseDto>(mcpPath(docId), { timeoutMs: CRUD_TIMEOUT_MS }),

    previewMcpProposal(docId, proposalId) {
      return transport.requestJson<McpProposalPreviewDto>(
        mcpPath(docId, `/${encodeURIComponent(proposalId)}/preview`),
        { timeoutMs: CRUD_TIMEOUT_MS }
      );
    },

    decideMcpProposal(docId, proposalId, payload) {
      return postJson<McpDecideResponseDto>(
        transport,
        mcpPath(docId, `/${encodeURIComponent(proposalId)}/decide`),
        payload,
        { timeoutMs: CRUD_TIMEOUT_MS }
      );
    }
  };
}
