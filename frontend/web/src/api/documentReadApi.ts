/**
 * Startup read-only document endpoints (`getHealth`, `listDocuments`, `getDocument`, `getLayout`, `listVersions`, `resetSample`).
 */

import { docUrl, postJson, type TransportPort } from "./transport";
import type { DocumentMutationResult } from "./documentApi";
import type {
  ArchitectureDocument,
  DocumentLayoutResponse,
  DocumentSummary,
  HealthResponse,
  VersionSummary
} from "./types";

export function createDocumentReadApi(transport: TransportPort) {
  return {
    getHealth: () => transport.requestJson<HealthResponse>("/api/v1/health"),

    async listDocuments(): Promise<DocumentSummary[]> {
      return (await transport.requestJson<{ documents: DocumentSummary[] }>("/api/v1/documents"))
        .documents;
    },

    async getDocument(docId: string): Promise<ArchitectureDocument> {
      return (
        await transport.requestJson<{ document: ArchitectureDocument }>(docUrl(docId))
      ).document;
    },

    resetSample(docId: string) {
      return postJson<DocumentMutationResult & { reset: boolean }>(
        transport,
        docUrl(docId, "/reset-sample")
      );
    },

    getLayout(docId: string, pageId?: string) {
      const qs = pageId ? `?page_id=${encodeURIComponent(pageId)}` : "";
      return transport.requestJson<DocumentLayoutResponse>(docUrl(docId, `/layout${qs}`));
    },

    async listVersions(docId: string): Promise<VersionSummary[]> {
      return (
        await transport.requestJson<{ versions: VersionSummary[] }>(docUrl(docId, "/versions"))
      ).versions;
    }
  };
}
