/**
 * Document, atomic canvas command, layout/topology patch, version history, and export API port.
 */

import { createDocumentReadApi, type DocumentReadApiPort } from "./documentReadApi";
import { createDocumentWriteApi, type DocumentWriteApiPort } from "./documentWriteApi";
import type { BinaryTransportPort, JsonTransportPort } from "../transport";
import type { DocumentMutationResult } from "../types";

export type { DocumentMutationResult, DocumentReadApiPort, DocumentWriteApiPort };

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
