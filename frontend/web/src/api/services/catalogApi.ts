/**
 * AWS Catalog search, authoritative metadata, official icon sync, and deduped icon loading port.
 */

import { LONG_TIMEOUT_MS, type IconTransportPort, type JsonTransportPort } from "../transport";
import type {
  CatalogMetadataResponse,
  CatalogSearchResponse,
  CatalogSyncResponse
} from "../types";

export interface IconLoaderPort {
  fetchIconDataUrl(assetPath: string): Promise<string | null>;
}

export interface CatalogApiPort extends IconLoaderPort {
  searchCatalog(q: string, limit?: number): Promise<CatalogSearchResponse>;
  getCatalogMetadata(): Promise<CatalogMetadataResponse>;
  syncCatalog(): Promise<CatalogSyncResponse>;
}

export function createCatalogApi(transport: JsonTransportPort & IconTransportPort): CatalogApiPort;
export function createCatalogApi(json: JsonTransportPort, icons: IconTransportPort): CatalogApiPort;
export function createCatalogApi(
  transport: JsonTransportPort & Partial<IconTransportPort>,
  icons?: IconTransportPort
): CatalogApiPort {
  const iconPort: IconTransportPort = icons ?? {
    fetchIconDataUrl: (assetPath) =>
      typeof transport.fetchIconDataUrl === "function"
        ? transport.fetchIconDataUrl(assetPath)
        : Promise.resolve(null),
    invalidateIcons: () => transport.invalidateIcons?.()
  };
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
      iconPort.invalidateIcons?.();
      return res;
    },

    fetchIconDataUrl(assetPath: string) {
      return iconPort.fetchIconDataUrl(assetPath);
    }
  };
}
