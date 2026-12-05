/**
 * Presentation helpers for AWS containers, hierarchy tree traversal, and catalog metadata lookup.
 * Authoritative rules and service descriptions come from Rust `GET /api/v1/catalog/metadata`.
 */

import type {
  BuiltinContainerMeta,
  CatalogMetadataResponse,
  CatalogServiceMetadata,
  TopologyContainer
} from "../api/types";

export interface ContainerStyleSpec {
  border: string;
  bg: string;
  headerBg: string;
  headerText: string;
  badgeBg: string;
  badge: string;
  minimalHeader?: boolean;
}

const DEFAULT_GROUP_ASSETS: ReadonlyArray<[string, string]> = [
  ["aws_cloud", "icons/groups/aws-cloud-logo_dark.svg"],
  ["vpc", "icons/groups/virtual-private-cloud-vpc.svg"],
  ["private_subnet", "icons/groups/private-subnet.svg"],
  ["public_subnet", "icons/groups/public-subnet.svg"],
  ["region", "icons/groups/region.svg"],
  ["auto_scaling", "icons/groups/auto-scaling-group.svg"],
  ["account", "icons/groups/aws-account.svg"]
];

/** Resolves a container icon asset from backend `builtin_containers` metadata (or minimal fallback). */
export function resolveContainerGroupAsset(
  kind: string,
  builtinContainers?: readonly BuiltinContainerMeta[],
  isDark = false
): string | null {
  const k = kind.toLowerCase();
  const normalizedKind = k === "cloud" ? "aws_cloud" : k;
  if (builtinContainers && builtinContainers.length > 0) {
    const match = builtinContainers.find((c) => c.kind.toLowerCase() === normalizedKind);
    if (match) {
      const picked = isDark && match.asset_dark ? match.asset_dark : match.asset;
      return picked || null;
    }
  }
  if (normalizedKind === "aws_cloud") {
    return isDark ? "icons/groups/aws-cloud-logo.svg" : "icons/groups/aws-cloud-logo_dark.svg";
  }
  const hit = DEFAULT_GROUP_ASSETS.find(([key]) => normalizedKind.includes(key));
  return hit ? hit[1] : null;
}

/** Shared cycle-safe depth computation for nested containers. */
export function computeContainerDepth(
  id: string,
  byId: ReadonlyMap<string, TopologyContainer>,
  seen = new Set<string>()
): number {
  if (seen.has(id)) return 0;
  seen.add(id);
  const c = byId.get(id);
  if (!c?.parent || !byId.has(c.parent)) return 0;
  return 1 + computeContainerDepth(c.parent, byId, seen);
}

/**
 * Shared cycle-safe ancestor/descendant collector: returns `rootId` plus all descendant
 * container IDs so parent pickers and cascade helpers never duplicate cycle walks.
 */
export function collectDescendantContainerIds(
  rootId: string,
  containers: readonly TopologyContainer[]
): Set<string> {
  const result = new Set<string>([rootId]);
  let added = true;
  while (added) {
    added = false;
    for (const c of containers) {
      if (c.parent && result.has(c.parent) && !result.has(c.id)) {
        result.add(c.id);
        added = true;
      }
    }
  }
  return result;
}

/** Shared cycle-safe check whether `parentId` (or any of its ancestors) is in `targetIds`. */
export function hasAncestorInSet(
  startParentId: string | null | undefined,
  targetIds: ReadonlySet<string>,
  parentById: ReadonlyMap<string, string | null>
): boolean {
  const visited = new Set<string>();
  let cur = startParentId ?? null;
  while (cur && !visited.has(cur)) {
    if (targetIds.has(cur)) return true;
    visited.add(cur);
    cur = parentById.get(cur) ?? null;
  }
  return false;
}

export function getContainerStyle(kind: string, isDark: boolean): ContainerStyleSpec {
  const k = kind.toLowerCase();
  const mk = (
    border: string,
    bg: string,
    headerBg: string,
    headerText: string,
    badge: string,
    badgeBg = isDark ? "bg-white/10" : "bg-black/10",
    minimalHeader?: boolean
  ): ContainerStyleSpec => ({ border, bg, headerBg, headerText, badgeBg, badge, minimalHeader });

  if (k.includes("aws_cloud") || k === "cloud") {
    return isDark
      ? mk(
          "border-slate-400/60 border-2 border-solid",
          "bg-[#0f1f38]/65",
          "bg-[#1a2d4a]/95 border-b border-slate-400/30",
          "text-slate-100",
          "AWS Cloud",
          "bg-white/15"
        )
      : mk(
          "border-[#232F3E] border-2 border-solid",
          "bg-white/95",
          "bg-[#232F3E]",
          "text-white",
          "AWS Cloud",
          "bg-white/15"
        );
  }
  if (k.includes("region")) {
    return isDark
      ? mk(
          "border-[#22D3EE]/70 border-2 border-dashed",
          "bg-[#083344]/35",
          "bg-[#00A4A6]/25 border-b border-[#22D3EE]/25",
          "text-cyan-200",
          "Region"
        )
      : mk(
          "border-[#00A4A6] border-2 border-dashed",
          "bg-[#E6F6F7]/30",
          "bg-[#00A4A6]/15",
          "text-[#006B6D]",
          "Region"
        );
  }
  if (k.includes("vpc")) {
    return isDark
      ? mk(
          "border-[#34D399]/75 border-2 border-solid",
          "bg-[#052e16]/40",
          "bg-[#166534]/40 border-b border-[#34D399]/25",
          "text-emerald-200",
          "VPC"
        )
      : mk(
          "border-[#248814] border-2 border-solid",
          "bg-white/90",
          "bg-[#248814]/12",
          "text-[#1E6E10]",
          "VPC"
        );
  }
  if (k.includes("public_subnet")) {
    return isDark
      ? mk(
          "border-[#84CC16]/75 border border-solid",
          "bg-[#1a2e05]/45",
          "bg-[#3f6212]/40 border-b border-[#84CC16]/25",
          "text-lime-200",
          "Public Subnet"
        )
      : mk(
          "border-[#248814] border border-solid",
          "bg-[#F2F8F0]/75",
          "bg-[#248814]/12",
          "text-[#1E6E10]",
          "Public Subnet"
        );
  }
  if (k.includes("private_subnet") || k.includes("subnet")) {
    return isDark
      ? mk(
          "border-[#06B6D4]/75 border border-solid",
          "bg-[#083344]/45",
          "bg-[#155e75]/40 border-b border-[#06B6D4]/25",
          "text-cyan-200",
          "Private Subnet"
        )
      : mk(
          "border-[#00A4A6] border border-solid",
          "bg-[#E6F6F7]/65",
          "bg-[#00A4A6]/14",
          "text-[#006B6D]",
          "Private Subnet"
        );
  }
  if (k.includes("availability_zone") || k === "az") {
    return isDark
      ? mk(
          "border-[#38BDF8]/70 border border-dashed",
          "bg-[#0c4a6e]/30",
          "bg-[#075985]/35 border-b border-[#38BDF8]/25",
          "text-sky-200",
          "AZ"
        )
      : mk(
          "border-[#147EBA] border border-dashed",
          "bg-[#EFF8FC]/40",
          "bg-[#147EBA]/10",
          "text-[#147EBA]",
          "AZ"
        );
  }
  if (k.includes("security_group")) {
    return isDark
      ? mk(
          "border-[#FB7185]/75 border border-dashed",
          "bg-[#4c0519]/35",
          "bg-[#881337]/40 border-b border-[#FB7185]/25",
          "text-rose-200",
          "Security Group"
        )
      : mk(
          "border-[#DD344C] border border-dashed",
          "bg-[#FDF2F4]/40",
          "bg-[#DD344C]/10",
          "text-[#B51D35]",
          "Security Group"
        );
  }
  if (k.includes("component_group") || k === "custom" || k === "generic_group") {
    return isDark
      ? mk(
          "border-slate-400/65 border-[1.5px] border-dashed",
          "bg-slate-900/25",
          "bg-transparent",
          "text-slate-200",
          "Group",
          undefined,
          true
        )
      : mk(
          "border-slate-400 border-[1.5px] border-dashed",
          "bg-white/40",
          "bg-transparent",
          "text-slate-700",
          "Group",
          undefined,
          true
        );
  }
  const badge = kind.replace(/_/g, " ");
  return isDark
    ? mk(
        "border-slate-400/55 border border-dashed",
        "bg-slate-900/45",
        "bg-slate-800/70 border-b border-slate-500/30",
        "text-slate-200",
        badge
      )
    : mk(
        "border-[#7D8998] border border-dashed",
        "bg-white/60",
        "bg-slate-100/75",
        "text-slate-700",
        badge
      );
}

/** Builds a lowercase lookup index of curated service metadata from `GET /api/v1/catalog/metadata`. */
export function buildServiceMetadataIndex(
  metadata: CatalogMetadataResponse | null
): Map<string, CatalogServiceMetadata> {
  const index = new Map<string, CatalogServiceMetadata>();
  if (!metadata) return index;
  for (const svc of metadata.services) {
    index.set(svc.slug.toLowerCase(), svc);
    index.set(svc.entry_id.toLowerCase(), svc);
    index.set(svc.name.toLowerCase(), svc);
    if (svc.short_label) {
      index.set(svc.short_label.toLowerCase(), svc);
    }
  }
  return index;
}

/** Looks up authoritative service description from backend catalog metadata with clean generic fallback. */
export function lookupServiceDescription(
  slug: string,
  label: string,
  metadataIndex?: ReadonlyMap<string, CatalogServiceMetadata> | null
): string {
  if (metadataIndex && metadataIndex.size > 0) {
    const normalizedSlug = slug.toLowerCase().replace(/_/g, "-");
    const direct =
      metadataIndex.get(slug.toLowerCase()) ??
      metadataIndex.get(normalizedSlug) ??
      metadataIndex.get(label.trim().toLowerCase());
    if (direct?.description) {
      return direct.description;
    }
    for (const [key, meta] of metadataIndex) {
      if (meta.description && (normalizedSlug.includes(key) || key.includes(normalizedSlug))) {
        return meta.description;
      }
    }
  }
  const cleanLabel = label.trim() || slug.replace(/[-_]+/g, " ");
  return `Managed AWS cloud component (${cleanLabel}) integrated into your architecture.`;
}

export function formatShortServiceLabel(
  name: string,
  shortLabel?: string | null
): string {
  if (shortLabel && shortLabel.trim()) return shortLabel.trim();
  return name
    .replace(/^(Amazon|AWS)\s+/i, "")
    .replace(/\s+Service$/i, "")
    .trim();
}
