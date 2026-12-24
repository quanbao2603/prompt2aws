/**
 * Catalog index, icon asset resolution, and health/capability state (`S4-4`).
 */

import { useCallback, useState } from "react";

import type { CatalogApiPort, DocumentReadApiPort } from "../../api/client";
import type {
  CatalogIconEntry,
  CatalogMetadataResponse,
  HealthCapabilities,
  NetworkState
} from "../../api/types";
import { buildIconAssetIndex } from "../../canvas/docHelpers";

export type CatalogIndexApiPort = Pick<
  CatalogApiPort,
  "searchCatalog" | "getCatalogMetadata" | "syncCatalog"
> &
  Pick<DocumentReadApiPort, "getHealth">;

export interface UseCatalogIndexOptions {
  api: CatalogIndexApiPort;
  showInfo?: (msg: string) => void;
  showError?: (err: unknown) => void;
}

export function useCatalogIndex({ api, showInfo, showError }: UseCatalogIndexOptions) {
  const [networkState, setNetworkState] = useState<NetworkState>("local-only");
  const [catalogMode, setCatalogMode] = useState("metadata-only");
  const [capabilities, setCapabilities] = useState<HealthCapabilities | undefined>();
  const [iconAssetBySlug, setIconAssetBySlug] = useState<Record<string, string>>({});
  const [catalogEntries, setCatalogEntries] = useState<CatalogIconEntry[]>([]);
  const [catalogMetadata, setCatalogMetadata] = useState<CatalogMetadataResponse | null>(null);
  const [catalogRevision, setCatalogRevision] = useState(0);

  const refreshCatalogIndex = useCallback(async () => {
    const [health, catalog, metadata] = await Promise.all([
      api.getHealth(),
      api.searchCatalog("", 1000).catch(() => null),
      api.getCatalogMetadata().catch(() => null)
    ]);
    setNetworkState(health.network_state);
    const resolvedCatalogMode = catalog?.asset_mode ?? health.catalog_asset_mode ?? "metadata-only";
    setCatalogMode(resolvedCatalogMode);
    if (health.capabilities) setCapabilities(health.capabilities);
    if (metadata) setCatalogMetadata(metadata);
    if (catalog) {
      setCatalogEntries(catalog.results);
      setIconAssetBySlug(
        resolvedCatalogMode === "with-assets" ? buildIconAssetIndex(catalog.results) : {}
      );
    }
  }, [api]);

  const handleSyncCatalog = useCallback(
    async (onAfterSync?: () => Promise<void>) => {
      try {
        const { execSyncCatalog } = await import("../actions/documentMutationActions");
        await execSyncCatalog(
          api,
          setCatalogMode,
          setCatalogRevision,
          onAfterSync ?? refreshCatalogIndex,
          showInfo ?? (() => undefined)
        );
      } catch (err) {
        showError?.(err);
      }
    },
    [api, refreshCatalogIndex, showError, showInfo]
  );

  return {
    networkState,
    catalogMode,
    capabilities,
    iconAssetBySlug,
    catalogEntries,
    catalogMetadata,
    catalogRevision,
    refreshCatalogIndex,
    handleSyncCatalog
  };
}
