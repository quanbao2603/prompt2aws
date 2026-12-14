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

export interface DeepLinkLocation {
  docId: string;
  pageId: string;
  proposalId: string;
}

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

function readParamSafe(params: URLSearchParams, key: string): string {
  const val = params.get(key);
  return val ? val.trim() : "";
}

export function readDeepLinkFromLocation(): DeepLinkLocation {
  if (typeof window === "undefined") {
    return { docId: "", pageId: "", proposalId: "" };
  }
  const rawHash = window.location.hash.startsWith("#")
    ? window.location.hash.slice(1)
    : window.location.hash;
  const rawSearch = window.location.search.startsWith("?")
    ? window.location.search.slice(1)
    : window.location.search;
  const hashParams = new URLSearchParams(rawHash);
  const queryParams = new URLSearchParams(rawSearch);
  return {
    docId: readParamSafe(hashParams, "doc") || readParamSafe(queryParams, "doc"),
    pageId: readParamSafe(hashParams, "page") || readParamSafe(queryParams, "page"),
    proposalId: readParamSafe(hashParams, "proposal") || readParamSafe(queryParams, "proposal")
  };
}

export function readDocIdFromHash(): string {
  return readDeepLinkFromLocation().docId;
}

export function readPageIdFromHash(): string {
  return readDeepLinkFromLocation().pageId;
}

export function readProposalIdFromHash(): string {
  return readDeepLinkFromLocation().proposalId;
}

export function writeDocIdToHash(
  docId: string,
  pageId?: string,
  proposalId?: string | null
): void {
  if (typeof window === "undefined") return;
  const effectiveProposal =
    proposalId === undefined ? readProposalIdFromHash() : (proposalId ?? "").trim();
  const parts: string[] = [];
  if (docId) parts.push(`doc=${encodeURIComponent(docId)}`);
  if (docId && pageId) parts.push(`page=${encodeURIComponent(pageId)}`);
  if (effectiveProposal) parts.push(`proposal=${encodeURIComponent(effectiveProposal)}`);
  const target = parts.length > 0 ? `#${parts.join("&")}` : "";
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
