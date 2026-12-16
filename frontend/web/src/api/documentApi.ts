/**
 * Document, atomic canvas command, layout/topology patch, version history, and export API port.
 */

import { createDocumentReadApi, type DocumentReadApiPort } from "./documentReadApi";
import { createDocumentWriteApi, type DocumentWriteApiPort } from "./documentWriteApi";
import type { BinaryTransportPort, JsonTransportPort } from "./transport";
import type {
  ArchitectureDocument,
  DocumentSummary,
  LayoutResult,
  ValidationReport,
  VersionSummary
} from "./types";

export interface DocumentMutationResult {
  document: ArchitectureDocument;
  topology_fingerprint: string;
  full_fingerprint: string;
  summary: DocumentSummary;
  version: VersionSummary;
  validation: ValidationReport;
  layouts: LayoutResult[];
}

export type { DocumentReadApiPort, DocumentWriteApiPort };

export interface DocumentApiPort extends DocumentReadApiPort, DocumentWriteApiPort {}

export function createDocumentApi(
  transport: JsonTransportPort & Partial<BinaryTransportPort>,
  binary?: BinaryTransportPort
): DocumentApiPort {
  return {
    ...createDocumentReadApi(transport),
    ...createDocumentWriteApi(transport, binary)
  };
}
