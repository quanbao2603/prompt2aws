/**
 * Workbench domain API port: Terraform HCL baseline, Pricing, Simulation, and Discovery.
 */

import {
  CRUD_TIMEOUT_MS,
  DISCOVERY_TIMEOUT_MS,
  SIMULATION_TIMEOUT_MS,
  type TransportPort
} from "./transport";
import type {
  DiscoveryPreviewResponse,
  DiscoveryTargetName,
  DiscoveryTargetsResponse,
  IacTargetFormat,
  McpDecideRequestDto,
  McpDecideResponseDto,
  McpProposalListResponseDto,
  McpProposalPreviewDto,
  PricingReport,
  PricingWhatIfOverride,
  SimulationRun,
  TerraformBundle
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
  getPricingReport(
    docId: string,
    options?: { region?: string; pageId?: string }
  ): Promise<PricingReport>;
  estimatePricingWhatIf(
    docId: string,
    payload: { region?: string; page_id?: string; overrides: Record<string, PricingWhatIfOverride> }
  ): Promise<PricingReport>;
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

export function createWorkbenchApi(transport: TransportPort): WorkbenchApiPort {
  const getIacBundle = async (
    docId: string,
    format: IacTargetFormat = "terraform"
  ): Promise<TerraformBundle> => {
    const qs = format && format !== "terraform" ? `?format=${encodeURIComponent(format)}` : "";
    const body = await transport.requestJson<{ bundle: TerraformBundle }>(
      `/api/v1/documents/${encodeURIComponent(docId)}/workbench/terraform${qs}`
    );
    return body.bundle;
  };

  return {
    getIacBundle,

    getTerraformBundle(docId) {
      return getIacBundle(docId, "terraform");
    },

    async getPricingReport(docId, options) {
      const qs = new URLSearchParams();
      if (options?.region) qs.set("region", options.region);
      if (options?.pageId) qs.set("page_id", options.pageId);
      const q = qs.toString() ? `?${qs.toString()}` : "";
      const body = await transport.requestJson<{ pricing: PricingReport }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/workbench/pricing${q}`
      );
      return body.pricing;
    },

    async estimatePricingWhatIf(docId, payload) {
      const body = await transport.requestJson<{ pricing: PricingReport }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/workbench/pricing`,
        {
          method: "POST",
          timeoutMs: CRUD_TIMEOUT_MS,
          body: JSON.stringify(payload)
        }
      );
      return body.pricing;
    },

    async runSimulation(docId, config) {
      const body = await transport.requestJson<{ simulation: SimulationRun }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/workbench/simulate`,
        {
          method: "POST",
          timeoutMs: SIMULATION_TIMEOUT_MS,
          body: JSON.stringify(config)
        }
      );
      return body.simulation;
    },

    getDiscoveryTargets() {
      return transport.requestJson<DiscoveryTargetsResponse>("/api/v1/discovery/targets", {
        timeoutMs: CRUD_TIMEOUT_MS
      });
    },

    runDiscoveryPreview(options) {
      const requested = options.requestedServices?.map((s) => s.trim()).filter(Boolean);
      return transport.requestJson<DiscoveryPreviewResponse>("/api/v1/discovery/preview", {
        method: "POST",
        timeoutMs: DISCOVERY_TIMEOUT_MS,
        body: JSON.stringify({
          target: options.target ?? "mock",
          region: options.region ?? "us-east-1",
          ...(options.profile ? { profile: options.profile } : {}),
          ...(options.ministackEndpoint
            ? { ministack_endpoint: options.ministackEndpoint }
            : {}),
          ...(requested && requested.length > 0 ? { requested_services: requested } : {}),
          document_id: options.documentId,
          merge_into_document_id: options.mergeIntoDocumentId
        })
      });
    },

    listMcpProposals(docId) {
      const path = docId
        ? `/api/v1/documents/${encodeURIComponent(docId)}/mcp-proposals`
        : "/api/v1/mcp-proposals";
      return transport.requestJson<McpProposalListResponseDto>(path, { timeoutMs: CRUD_TIMEOUT_MS });
    },

    previewMcpProposal(docId, proposalId) {
      const pid = encodeURIComponent(proposalId);
      const path = docId
        ? `/api/v1/documents/${encodeURIComponent(docId)}/mcp-proposals/${pid}/preview`
        : `/api/v1/mcp-proposals/${pid}/preview`;
      return transport.requestJson<McpProposalPreviewDto>(path, { timeoutMs: CRUD_TIMEOUT_MS });
    },

    decideMcpProposal(docId, proposalId, payload) {
      const pid = encodeURIComponent(proposalId);
      const path = docId
        ? `/api/v1/documents/${encodeURIComponent(docId)}/mcp-proposals/${pid}/decide`
        : `/api/v1/mcp-proposals/${pid}/decide`;
      return transport.requestJson<McpDecideResponseDto>(path, {
        method: "POST",
        timeoutMs: CRUD_TIMEOUT_MS,
        body: JSON.stringify(payload)
      });
    }
  };
}
