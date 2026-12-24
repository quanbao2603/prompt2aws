/**
 * Workbench DTOs barrel: Terraform, Pricing, Simulation, Discovery, Drift, MiniStack, and IaC Import.
 */

export * from "./cloud/governance";
export * from "./simulation";
export * from "./pricing";
export * from "./cloud/discovery";
export * from "./cloud/drift";
export * from "./cloud/ministack";

export type IacTargetFormat = "terraform" | "cloudformation" | "cdk";

export interface TerraformBundle {
  provenance: {
    generator_version: string;
    document_id: string;
    document_revision: number;
    page_id: string;
    topology_fingerprint: string;
    catalog_content_hash: string;
  };
  files: Record<string, string>;
  mapped_resources: string[];
  unmapped_ids: string[];
  warnings: Array<{ code: string; element_id: string; message: string }>;
  requires_approval: boolean;
}
