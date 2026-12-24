/**
 * Startup read-only document endpoints (`getHealth`, `listDocuments`, `getDocument`, `getLayout`, `listVersions`, `resetSample`).
 */

import { docUrl, postJson, type JsonTransportPort } from "../transport";
import type {
  ArchitectureDocument,
  DocumentLayoutResponse,
  DocumentMutationResult,
  DocumentSummary,
  HealthResponse,
  HistoryCursorDto,
  SampleTemplateCatalogEntry,
  VersionListResponseDto,
  VersionSummary
} from "../types";

export interface DocumentReadApiPort {
  getHealth(): Promise<HealthResponse>;
  listDocuments(): Promise<DocumentSummary[]>;
  getDocument(docId: string): Promise<ArchitectureDocument>;
  resetSample(docId: string): Promise<DocumentMutationResult & { reset: boolean }>;
  getLayout(docId: string, pageId?: string): Promise<DocumentLayoutResponse>;
  listVersionHistory(docId: string): Promise<VersionListResponseDto>;
  getCachedHistoryCursor(docId: string): HistoryCursorDto | null;
  listVersions(docId: string): Promise<VersionSummary[]>;
  listSamples?(): Promise<SampleTemplateCatalogEntry[]>;
}

export function createDocumentReadApi(transport: JsonTransportPort): DocumentReadApiPort {
  const cursorCache = new Map<string, HistoryCursorDto>();
  let samplesCache: Promise<SampleTemplateCatalogEntry[]> | null = null;

  const listVersionHistory = async (docId: string): Promise<VersionListResponseDto> => {
    const res = await transport.requestJson<VersionListResponseDto>(docUrl(docId, "/versions"));
    if (res.history_cursor) {
      cursorCache.set(docId, res.history_cursor);
    }
    return res;
  };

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

    listVersionHistory,

    getCachedHistoryCursor(docId: string): HistoryCursorDto | null {
      return cursorCache.get(docId) ?? null;
    },

    async listVersions(docId: string): Promise<VersionSummary[]> {
      return (await listVersionHistory(docId)).versions;
    },

    listSamples(): Promise<SampleTemplateCatalogEntry[]> {
      if (!samplesCache) {
        samplesCache = transport
          .requestJson<{ samples: SampleTemplateCatalogEntry[] }>("/api/v1/samples")
          .then((res) => res.samples)
          .catch((err) => {
            samplesCache = null;
            throw err;
          });
      }
      return samplesCache;
    }
  };
}
