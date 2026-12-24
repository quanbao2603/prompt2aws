import type { IacTargetFormat } from "./workbench";

export interface IacEmitSettings {
  project_name: string;
  region: string;
  environment: string;
  provider_version: string;
  include_default_tags: boolean;
  extra_tags: Record<string, string>;
}

export type IacBundleQueryOptions = Partial<IacEmitSettings> & {
  pageId?: string;
  allPages?: boolean;
};

export interface IacAiEnhanceRequest {
  format: IacTargetFormat;
  page_id?: string;
  all_pages?: boolean;
  instructions?: string;
  region?: string;
  project_name?: string;
  environment?: string;
  provider_version?: string;
  include_default_tags?: boolean;
  extra_tags?: Record<string, string>;
  model_profile_id?: string;
  provider?: string;
  model?: string;
}

export interface IacAiEnhanceResponse {
  request_id: string;
  provider_id: string;
  model_id: string;
  format: IacTargetFormat;
  files: Record<string, string>;
  changed_files: string[];
  summary: string;
  highlights: string[];
  hcl_validation?: {
    valid: boolean;
    mode: string;
    files_hashes: Record<string, string>;
    block_count: number;
    resource_addresses: string[];
    diagnostics: Array<{
      code: string;
      severity: "error" | "warning";
      file: string;
      line: number;
      message: string;
    }>;
  } | null;
  prompt_redactions: number;
  output_redactions: number;
  mode: string;
  requires_approval: boolean;
}
