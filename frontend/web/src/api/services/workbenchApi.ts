/**
 * Workbench domain API port: Terraform HCL baseline, Pricing, Simulation, and Discovery.
 */

import {
  AI_REQUEST_TIMEOUT_MS,
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  docUrl,
  postJson,
  requireBinaryTransport,
  SIMULATION_TIMEOUT_MS,
  type BinaryTransportPort,
  type JsonTransportPort
} from "../transport";
import type {
  AwsSsoCredentialsGrantDto,
  AwsSsoDeviceAuthDto,
  AwsSsoPollResponseDto,
  AwsSsoRoleDto,
  BudgetEstimateEvaluation,
  DiscoveryPreviewResponse,
  DiscoveryTargetName,
  DiscoveryTargetsResponse,
  IacAiEnhanceRequest,
  IacAiEnhanceResponse,
  IacBundleQueryOptions,
  IacEmitSettings,
  IacTargetFormat,
  LivePricingRequest,
  LivePricingResponse,
  McpDecideRequestDto,
  McpDecideResponseDto,
  McpProposalListResponseDto,
  McpProposalPreviewDto,
  MinistackHealthResult,
  MiniStackDeployReport,
  MiniStackHybridResponse,
  MiniStackPlanReport,
  PricingCatalogMetadata,
  SandboxConsoleRequest,
  SandboxConsoleResponse,
  PricingReport,
  PricingSyncResult,
  PricingWhatIfOverride,
  SimulationRequestConfig,
  SimulationRun,
  TerraformBundle,
  WorkloadPreset
} from "../types";

export interface RunDiscoveryPreviewOptions {
  target?: DiscoveryTargetName;
  region?: string;
  profile?: string;
  ministackEndpoint?: string;
  awsSessionId?: string;
  accessKeyId?: string;
  secretAccessKey?: string;
  sessionToken?: string;
  requestedServices?: string[];
  documentId?: string;
  mergeIntoDocumentId?: string;
  documentTitle?: string;
  mergePageId?: string;
}

export interface WorkbenchApiPort {
  getTerraformBundle(docId: string, settings?: IacBundleQueryOptions): Promise<TerraformBundle>;
  getIacBundle(docId: string, format?: IacTargetFormat, settings?: IacBundleQueryOptions): Promise<TerraformBundle>;
  downloadIacBundleZip(docId: string, format?: IacTargetFormat, pageId?: string, settings?: IacBundleQueryOptions): Promise<Blob>;
  downloadCustomIacZip?(docId: string, format: IacTargetFormat, files: Record<string, string>): Promise<Blob>;
  enhanceIacWithAi?(docId: string, payload: IacAiEnhanceRequest): Promise<IacAiEnhanceResponse>;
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
  syncOfficialPricing?(payload?: { regions?: string[]; services?: string[]; document_id?: string; all?: boolean; only_missing?: boolean }): Promise<PricingSyncResult>;
  runSimulation(docId: string, config: SimulationRequestConfig): Promise<SimulationRun>;
  getDiscoveryTargets(): Promise<DiscoveryTargetsResponse>;
  runDiscoveryPreview(options: RunDiscoveryPreviewOptions): Promise<DiscoveryPreviewResponse>;
  testMinistackConnection?(endpoint: string): Promise<MinistackHealthResult>;
  planMinistackSandbox?(docId: string, opts?: { page_id?: string; endpoint?: string; region?: string }): Promise<MiniStackPlanReport>;
  deployMinistackSandbox?(docId: string, opts?: { page_id?: string; endpoint?: string; region?: string }): Promise<MiniStackDeployReport>;
  teardownMinistackSandbox?(docId: string, opts?: { page_id?: string; endpoint?: string; region?: string }): Promise<MiniStackDeployReport>;
  simulateMinistackHybrid?(docId: string, opts?: { page_id?: string; endpoint?: string; region?: string; seed?: number; initial_requests?: number; max_events?: number; node_ids?: string[] }): Promise<MiniStackHybridResponse>;
  runMinistackConsole?(payload: SandboxConsoleRequest): Promise<SandboxConsoleResponse>;
  startAwsSso(payload: { start_url: string; sso_region: string }): Promise<AwsSsoDeviceAuthDto>;
  pollAwsSso(deviceSessionId: string): Promise<AwsSsoPollResponseDto>;
  listAwsSsoRoles(deviceSessionId: string, accountId: string): Promise<AwsSsoRoleDto[]>;
  assumeAwsSsoRole(payload: { device_session_id: string; account_id: string; role_name: string }): Promise<AwsSsoCredentialsGrantDto>;
  clearAwsSsoSession(sessionId: string): Promise<void>;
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
  const appendIacSettings = (qs: URLSearchParams, settings?: Partial<IacEmitSettings> & { pageId?: string; allPages?: boolean }) => {
    if (!settings) return;
    if (settings.allPages) {
      qs.set("all_pages", "true");
      qs.delete("page_id");
    } else if (settings.pageId?.trim()) {
      qs.set("page_id", settings.pageId.trim());
    }
    if (settings.region?.trim()) qs.set("region", settings.region.trim());
    if (settings.project_name?.trim()) qs.set("project_name", settings.project_name.trim());
    if (settings.environment?.trim()) qs.set("environment", settings.environment.trim());
    if (settings.provider_version?.trim()) qs.set("provider_version", settings.provider_version.trim());
    if (settings.include_default_tags) qs.set("include_default_tags", "true");
    const tagPairs = Object.entries(settings.extra_tags ?? {})
      .map(([k, v]) => [k.trim(), v.trim()] as const)
      .filter(([k, v]) => k.length > 0 && v.length > 0)
      .map(([k, v]) => `${k}=${v}`);
    if (tagPairs.length > 0) qs.set("tags", tagPairs.join(","));
  };

  const getIacBundle = async (
    docId: string,
    format: IacTargetFormat = "terraform",
    settings?: IacBundleQueryOptions
  ): Promise<TerraformBundle> => {
    const qs = new URLSearchParams();
    if (format && format !== "terraform") qs.set("format", format);
    appendIacSettings(qs, settings);
    const query = qs.toString() ? `?${qs.toString()}` : "";
    const body = await transport.requestJson<{ bundle: TerraformBundle }>(
      docUrl(docId, `/workbench/terraform${query}`)
    );
    return body.bundle;
  };

  const mcpPath = (docId: string | null, sub = "") =>
    docId ? docUrl(docId, `/mcp-proposals${sub}`) : `/api/v1/mcp-proposals${sub}`;

  const withEval = (b: { pricing: PricingReport; budget_evaluation?: BudgetEstimateEvaluation }): PricingReport =>
    b.budget_evaluation ? { ...b.pricing, budget_evaluation: b.budget_evaluation } : b.pricing;

  return {
    getIacBundle,
    getTerraformBundle: (docId, settings) => getIacBundle(docId, "terraform", settings),
    async downloadIacBundleZip(docId, format = "terraform", pageId, settings) {
      const bin = requireBinaryTransport(transport, binary, "ZIP download requires binary transport support.");
      const qs = new URLSearchParams();
      if (format && format !== "terraform") qs.set("format", format);
      if (pageId && !settings?.allPages) qs.set("page_id", pageId);
      appendIacSettings(qs, settings);
      const buf = await bin.requestArrayBuffer(docUrl(docId, `/iac/bundle.zip${qs.toString() ? `?${qs}` : ""}`), { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return new Blob([buf], { type: "application/zip" });
    },
    async downloadCustomIacZip(docId, format, files) {
      const bin = requireBinaryTransport(transport, binary, "ZIP download requires binary transport support.");
      const buf = await bin.requestArrayBuffer(docUrl(docId, "/iac/bundle.zip"), {
        method: "POST",
        includeJsonContentType: true,
        body: JSON.stringify({ format, files }),
        timeoutMs: DISCOVERY_TIMEOUT_MS
      });
      return new Blob([buf], { type: "application/zip" });
    },
    async enhanceIacWithAi(docId, payload) {
      const res = await postJson<{ enhancement: IacAiEnhanceResponse }>(
        transport,
        docUrl(docId, "/iac/ai-enhance"),
        payload,
        { timeoutMs: AI_REQUEST_TIMEOUT_MS }
      );
      return res.enhancement;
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
        ...(options.awsSessionId ? { aws_session_id: options.awsSessionId } : {}),
        ...(options.accessKeyId ? { access_key_id: options.accessKeyId } : {}),
        ...(options.secretAccessKey ? { secret_access_key: options.secretAccessKey } : {}),
        ...(options.sessionToken ? { session_token: options.sessionToken } : {}),
        ...(requested?.length ? { requested_services: requested } : {}),
        ...(options.documentTitle?.trim() ? { document_title: options.documentTitle.trim() } : {}),
        ...(options.mergePageId ? { merge_page_id: options.mergePageId } : {}),
        document_id: options.documentId, merge_into_document_id: options.mergeIntoDocumentId
      }, { timeoutMs: DISCOVERY_TIMEOUT_MS });
    },
    testMinistackConnection: (endpoint) =>
      postJson<MinistackHealthResult>(transport, "/api/v1/discovery/test-ministack", { endpoint }, { timeoutMs: CRUD_TIMEOUT_MS }),
    async planMinistackSandbox(docId, opts) {
      const b = await postJson<{ plan: MiniStackPlanReport }>(
        transport,
        docUrl(docId, "/ministack/plan"),
        { page_id: opts?.page_id, endpoint: opts?.endpoint, region: opts?.region },
        { timeoutMs: CRUD_TIMEOUT_MS }
      );
      return b.plan;
    },
    async deployMinistackSandbox(docId, opts) {
      const b = await postJson<{ deploy: MiniStackDeployReport }>(
        transport,
        docUrl(docId, "/ministack/deploy"),
        { page_id: opts?.page_id, endpoint: opts?.endpoint, region: opts?.region },
        { timeoutMs: DISCOVERY_TIMEOUT_MS }
      );
      return b.deploy;
    },
    async teardownMinistackSandbox(docId, opts) {
      const b = await postJson<{ teardown: MiniStackDeployReport }>(
        transport,
        docUrl(docId, "/ministack/teardown"),
        { page_id: opts?.page_id, endpoint: opts?.endpoint, region: opts?.region },
        { timeoutMs: DISCOVERY_TIMEOUT_MS }
      );
      return b.teardown;
    },
    simulateMinistackHybrid: (docId, opts) =>
      postJson<MiniStackHybridResponse>(
        transport,
        docUrl(docId, "/ministack/simulate-hybrid"),
        {
          page_id: opts?.page_id,
          endpoint: opts?.endpoint,
          region: opts?.region,
          ...(opts?.seed !== undefined ? { seed: opts.seed } : {}),
          ...(opts?.initial_requests !== undefined ? { initial_requests: opts.initial_requests } : {}),
          ...(opts?.max_events !== undefined ? { max_events: opts.max_events } : {}),
          ...(opts?.node_ids?.length ? { node_ids: opts.node_ids } : {})
        },
        { timeoutMs: SIMULATION_TIMEOUT_MS }
      ),
    async runMinistackConsole(payload) {
      const b = await postJson<{ result: SandboxConsoleResponse }>(
        transport,
        "/api/v1/ministack/console",
        payload,
        { timeoutMs: DISCOVERY_TIMEOUT_MS }
      );
      return b.result;
    },
    async startAwsSso(payload) {
      const res = await postJson<{ device: AwsSsoDeviceAuthDto }>(transport, "/api/v1/aws/sso/start", payload, { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return res.device;
    },
    pollAwsSso: (deviceSessionId) =>
      postJson<AwsSsoPollResponseDto>(transport, "/api/v1/aws/sso/poll", { device_session_id: deviceSessionId }, { timeoutMs: DISCOVERY_TIMEOUT_MS }),
    async listAwsSsoRoles(deviceSessionId, accountId) {
      const res = await postJson<{ roles: AwsSsoRoleDto[] }>(transport, "/api/v1/aws/sso/roles", { device_session_id: deviceSessionId, account_id: accountId }, { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return res.roles;
    },
    async assumeAwsSsoRole(payload) {
      const res = await postJson<{ credentials: AwsSsoCredentialsGrantDto }>(transport, "/api/v1/aws/sso/credentials", payload, { timeoutMs: DISCOVERY_TIMEOUT_MS });
      return res.credentials;
    },
    async clearAwsSsoSession(sessionId) {
      await postJson(transport, "/api/v1/aws/sso/clear", { session_id: sessionId }, { timeoutMs: CRUD_TIMEOUT_MS });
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
