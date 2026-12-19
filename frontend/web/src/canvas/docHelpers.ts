import type { ArchitectureDocument, CatalogIconEntry, WorkbenchTab } from "../api/types";

const EXAMPLE_DOC_PREFIXES = [
  "golden_aws_workload_discovery",
  "golden_logical_architecture",
  "golden_logical_order_platform",
  "golden_shorthand",
  "shorthand_serverless_api",
  "sample_ha_three_tier",
  "sample_event_driven_eda"
];

const VALID_WORKBENCH_TABS: ReadonlySet<string> = new Set<WorkbenchTab>([
  "canvas",
  "findings",
  "drift",
  "terraform",
  "pricing",
  "simulation",
  "discovery"
]);

export interface DeepLinkLocation {
  docId: string;
  pageId: string;
  tab: WorkbenchTab;
  home: boolean;
  proposalId: string;
}

export interface WriteRouteOptions {
  docId: string;
  pageId?: string;
  tab?: WorkbenchTab;
  home?: boolean;
  proposalId?: string | null;
  push?: boolean;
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

export function parseWorkbenchTab(raw: string): WorkbenchTab | "" {
  const normalized = raw.trim().toLowerCase();
  return VALID_WORKBENCH_TABS.has(normalized) ? (normalized as WorkbenchTab) : "";
}

function safeDecodeSegment(raw: string): string {
  try {
    return decodeURIComponent(raw);
  } catch {
    return raw;
  }
}

function readParamSafe(params: URLSearchParams, key: string): string {
  const val = params.get(key);
  return val ? val.trim() : "";
}

export function readDeepLinkFromLocation(): DeepLinkLocation {
  if (typeof window === "undefined") {
    return { docId: "", pageId: "", tab: "canvas", home: false, proposalId: "" };
  }
  const segments = window.location.pathname.split("/").filter(Boolean);
  let pathDoc = "";
  let pathTab: WorkbenchTab | "" = "";
  let pathHome = false;
  if (segments.length === 1) {
    if (segments[0] === "home") {
      pathHome = true;
    } else {
      pathTab = parseWorkbenchTab(safeDecodeSegment(segments[0]));
    }
  } else if (segments.length === 2 && segments[0] === "docs") {
    pathDoc = safeDecodeSegment(segments[1]).trim();
  } else if (segments.length === 3 && segments[0] === "docs") {
    pathDoc = safeDecodeSegment(segments[1]).trim();
    pathTab = parseWorkbenchTab(safeDecodeSegment(segments[2]));
  }
  const rawHash = window.location.hash.startsWith("#")
    ? window.location.hash.slice(1)
    : window.location.hash;
  const rawSearch = window.location.search.startsWith("?")
    ? window.location.search.slice(1)
    : window.location.search;
  const hashParams = new URLSearchParams(rawHash);
  const queryParams = new URLSearchParams(rawSearch);
  const hashDoc = readParamSafe(hashParams, "doc");
  const queryDoc = readParamSafe(queryParams, "doc");
  const docId = hashDoc || pathDoc || queryDoc;
  const pageId = readParamSafe(hashParams, "page") || readParamSafe(queryParams, "page");
  const tab =
    parseWorkbenchTab(readParamSafe(hashParams, "tab")) ||
    pathTab ||
    parseWorkbenchTab(readParamSafe(queryParams, "tab")) ||
    "canvas";
  const proposalId = readParamSafe(hashParams, "proposal") || readParamSafe(queryParams, "proposal");
  const home = !docId && pathHome && tab === "canvas";
  return { docId, pageId, tab, home, proposalId };
}

export function readTabFromLocation(): WorkbenchTab {
  return readDeepLinkFromLocation().tab;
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

export function buildRouteUrl(
  opts: Omit<WriteRouteOptions, "push"> & { proposalId?: string }
): string {
  const tab: WorkbenchTab =
    opts.tab && VALID_WORKBENCH_TABS.has(opts.tab) ? opts.tab : "canvas";
  const docId = opts.docId.trim();
  const pageId = (opts.pageId ?? "").trim();
  const proposalId = (opts.proposalId ?? "").trim();
  let pathname = "/";
  if (docId) {
    pathname =
      tab !== "canvas"
        ? `/docs/${encodeURIComponent(docId)}/${tab}`
        : `/docs/${encodeURIComponent(docId)}`;
  } else if (tab !== "canvas") {
    pathname = `/${tab}`;
  } else if (opts.home) {
    pathname = "/home";
  }
  const search = docId && pageId ? `?page=${encodeURIComponent(pageId)}` : "";
  const hash = proposalId ? `#proposal=${encodeURIComponent(proposalId)}` : "";
  return `${pathname}${search}${hash}`;
}

export function writeRouteToLocation(opts: WriteRouteOptions): void {
  if (typeof window === "undefined") return;
  const effectiveProposal =
    opts.proposalId === undefined ? readProposalIdFromHash() : (opts.proposalId ?? "").trim();
  const target = buildRouteUrl({ ...opts, proposalId: effectiveProposal });
  const current = `${window.location.pathname}${window.location.search}${window.location.hash}`;
  if (current !== target) {
    try {
      if (opts.push) {
        window.history.pushState(null, "", target);
      } else {
        window.history.replaceState(null, "", target);
      }
    } catch {
      // Ignore history errors in restricted sandboxes.
    }
  }
}

export function writeDocIdToHash(
  docId: string,
  pageId?: string,
  proposalId?: string | null,
  opts?: { tab?: WorkbenchTab; home?: boolean; push?: boolean }
): void {
  writeRouteToLocation({
    docId,
    pageId,
    proposalId,
    tab: opts?.tab,
    home: opts?.home,
    push: opts?.push
  });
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
