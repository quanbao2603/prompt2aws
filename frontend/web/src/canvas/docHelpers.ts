import type { ArchitectureDocument, CatalogIconEntry } from "../api/types";

const EXAMPLE_DOC_PREFIXES = [
  "golden_aws_workload_discovery",
  "golden_logical_architecture",
  "golden_logical_order_platform",
  "golden_shorthand",
  "shorthand_serverless_api",
  "sample_ha_three_tier",
  "sample_event_driven_eda"
];

export function isExampleDocumentId(id: string): boolean {
  return EXAMPLE_DOC_PREFIXES.some((p) => id.startsWith(p));
}

export function isExampleDocument(doc: ArchitectureDocument | null): boolean {
  if (!doc) return false;
  const tags = doc.meta.tags ?? [];
  if (tags.includes("user-project")) return false;
  if (tags.some((t) => t === "p2a-example" || t.startsWith("sample:"))) return true;
  return isExampleDocumentId(doc.meta.id);
}

export function readDocIdFromHash(): string {
  if (typeof window === "undefined") return "";
  const match = window.location.hash.match(/(?:^#|&)doc=([^&]+)/);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return "";
  }
}

export function readPageIdFromHash(): string {
  if (typeof window === "undefined") return "";
  const match = window.location.hash.match(/(?:^#|&)page=([^&]+)/);
  if (!match) return "";
  try {
    return decodeURIComponent(match[1]);
  } catch {
    return "";
  }
}

export function writeDocIdToHash(docId: string, pageId?: string): void {
  if (typeof window === "undefined") return;
  const target = docId
    ? pageId
      ? `#doc=${encodeURIComponent(docId)}&page=${encodeURIComponent(pageId)}`
      : `#doc=${encodeURIComponent(docId)}`
    : "";
  if (window.location.hash !== target) {
    try {
      window.history.replaceState(
        null,
        "",
        `${window.location.pathname}${window.location.search}${target}`
      );
    } catch {
      // Ignore history errors in restricted sandboxes.
    }
  }
}

export function buildIconAssetIndex(entries: CatalogIconEntry[]): Record<string, string> {
  const map: Record<string, string> = {};
  for (const item of entries) {
    if (!item.asset) continue;
    map[item.slug.toLowerCase()] = item.asset;
    map[item.id.toLowerCase()] = item.asset;
    if (item.name) map[item.name.toLowerCase()] = item.asset;
    if (item.aka) map[item.aka.toLowerCase()] = item.asset;
  }
  return map;
}
