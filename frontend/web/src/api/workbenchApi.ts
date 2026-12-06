/**
 * Workbench domain API port: Terraform HCL baseline, Pricing, Simulation, and Discovery.
 */

import { DISCOVERY_TIMEOUT_MS, SIMULATION_TIMEOUT_MS, type TransportPort } from "./transport";
import type {
  DiscoveryPreviewResponse,
  IacTargetFormat,
  PricingReport,
  SimulationRun,
  TerraformBundle
} from "./types";

export interface WorkbenchApiPort {
  getTerraformBundle(docId: string): Promise<TerraformBundle>;
  getIacBundle(docId: string, format?: IacTargetFormat): Promise<TerraformBundle>;
  getPricingReport(docId: string): Promise<PricingReport>;
  runSimulation(
    docId: string,
    config: { seed?: number; initial_requests?: number; max_events?: number }
  ): Promise<SimulationRun>;
  runDiscoveryPreview(options: {
    target?: "mock" | "ministack";
    region?: string;
    documentId?: string;
    mergeIntoDocumentId?: string;
  }): Promise<DiscoveryPreviewResponse>;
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

    async getPricingReport(docId) {
      const body = await transport.requestJson<{ pricing: PricingReport }>(
        `/api/v1/documents/${encodeURIComponent(docId)}/workbench/pricing`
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

    runDiscoveryPreview(options) {
      return transport.requestJson<DiscoveryPreviewResponse>("/api/v1/discovery/preview", {
        method: "POST",
        timeoutMs: DISCOVERY_TIMEOUT_MS,
        body: JSON.stringify({
          target: options.target ?? "mock",
          region: options.region ?? "us-east-1",
          document_id: options.documentId,
          merge_into_document_id: options.mergeIntoDocumentId
        })
      });
    }
  };
}
