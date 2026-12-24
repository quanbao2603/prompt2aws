/**
 * Single canonical protocol file-size and extension limits shared across
 * diagram/IaC import and workspace drift inspection (`p2a-application` / `p2a-ports`).
 */

import type { HealthCapabilities } from "./types";

export const MAX_IMPORT_BYTES = 2 * 1024 * 1024;
export const MAX_IAC_FILE_BYTES = 512 * 1024;

export const ALLOWED_IMPORT_EXTS = [
  ".yaml",
  ".yml",
  ".json",
  ".drawio",
  ".xml",
  ".tf",
  ".tf.json",
  ".template",
  ".hcl",
  ".mmd",
  ".mermaid"
] as const;

export const ALLOWED_DRIFT_IAC_EXTS = [
  ".tf",
  ".tfvars",
  ".json",
  ".yaml",
  ".yml"
] as const;

export interface ProtocolLimits {
  maxImportBytes: number;
  maxIacFileBytes: number;
  allowedImportExts: readonly string[];
  allowedDriftIacExts: readonly string[];
}

export function resolveProtocolLimits(capabilities?: HealthCapabilities): ProtocolLimits {
  return {
    maxImportBytes: capabilities?.max_import_bytes ?? MAX_IMPORT_BYTES,
    maxIacFileBytes: capabilities?.max_iac_file_bytes ?? MAX_IAC_FILE_BYTES,
    allowedImportExts: ALLOWED_IMPORT_EXTS,
    allowedDriftIacExts: ALLOWED_DRIFT_IAC_EXTS
  };
}
