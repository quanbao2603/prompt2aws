import type { CatalogIconEntry } from "./document";

export interface CatalogSearchResponse {
  api_version: string;
  asset_mode: string;
  total_icons?: number;
  release_date?: string | null;
  content_hash?: string;
  results: CatalogIconEntry[];
}

export interface CatalogServiceMetadata {
  entry_id: string;
  slug: string;
  name: string;
  scope: string;
  short_label?: string | null;
  description?: string | null;
  semantic_tags?: string[];
}

export interface BuiltinContainerMeta {
  id: string;
  kind: string;
  name: string;
  slug: string;
  aka?: string | null;
  asset: string;
  asset_dark?: string | null;
}

export interface CatalogMetadataResponse {
  api_version?: string;
  container_allowed_parents: Record<string, string[]>;
  services: CatalogServiceMetadata[];
  quick_connect_slugs: string[];
  builtin_containers: BuiltinContainerMeta[];
}

export interface CatalogSyncResponse {
  api_version: string;
  sync: {
    cache_dir: string;
    asset_mode: string;
    release_date?: string | null;
    content_hash: string;
    archive_sha256: string;
    total_icons: number;
    svg_assets_written: number;
    unchanged: boolean;
  };
}
