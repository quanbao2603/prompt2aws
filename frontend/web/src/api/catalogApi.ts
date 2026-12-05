/**
 * AWS Catalog search, authoritative metadata, official icon sync, and deduped icon loading port.
 */

import { LONG_TIMEOUT_MS, type HttpTransport } from "./httpTransport";
import type {
  CatalogMetadataResponse,
  CatalogSearchResponse,
  CatalogSyncResponse
} from "./types";

export interface IconLoaderPort {
  fetchIconDataUrl(assetPath: string): Promise<string | null>;
}

export interface CatalogApiPort extends IconLoaderPort {
  searchCatalog(q: string, limit?: number): Promise<CatalogSearchResponse>;
  getCatalogMetadata(): Promise<CatalogMetadataResponse>;
  syncCatalog(): Promise<CatalogSyncResponse>;
}

export function createCatalogApi(transport: HttpTransport): CatalogApiPort {
  return {
    searchCatalog(q: string, limit = 30) {
      const params = new URLSearchParams({ q, limit: String(limit) });
      return transport.requestJson<CatalogSearchResponse>(
        `/api/v1/catalog/search?${params.toString()}`
      );
    },

    getCatalogMetadata() {
      return transport.requestJson<CatalogMetadataResponse>("/api/v1/catalog/metadata");
    },

    async syncCatalog() {
      const res = await transport.requestJson<CatalogSyncResponse>("/api/v1/catalog/sync", {
        method: "POST",
        timeoutMs: LONG_TIMEOUT_MS
      });
      transport.invalidateIcons();
      return res;
    },

    fetchIconDataUrl(assetPath: string) {
      return transport.fetchIconDataUrl(assetPath);
    }
  };
}
