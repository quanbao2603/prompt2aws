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
  cls: string;
  badgeBg: string;
  badge: string;
  minimalHeader?: boolean;
}

const G = "icons/groups/";
const DEFAULT_GROUP_ASSETS: ReadonlyArray<[string, string]> = [
  ["aws_cloud", "aws-cloud-logo_dark"],
  ["vpc", "virtual-private-cloud-vpc"],
  ["private_subnet", "private-subnet"],
  ["public_subnet", "public-subnet"],
  ["region", "region"],
  ["auto_scaling", "auto-scaling-group"],
  ["account", "aws-account"]
];

export function resolveContainerGroupAsset(kind: string, builtins?: readonly BuiltinContainerMeta[], isDark = false): string | null {
  const k = kind.toLowerCase(), norm = k === "cloud" ? "aws_cloud" : k;
  const m = builtins?.find((c) => c.kind.toLowerCase() === norm);
  if (m) return (isDark && m.asset_dark ? m.asset_dark : m.asset) || null;
  if (norm === "aws_cloud") return `${G}aws-cloud-logo${isDark ? "" : "_dark"}.svg`;
  const hit = DEFAULT_GROUP_ASSETS.find(([key]) => norm.includes(key));
  return hit ? `${G}${hit[1]}.svg` : null;
}

export function computeContainerDepth(id: string, byId: ReadonlyMap<string, TopologyContainer>, seen = new Set<string>()): number {
  if (seen.has(id)) return 0;
  seen.add(id);
  const c = byId.get(id);
  return c?.parent && byId.has(c.parent) ? 1 + computeContainerDepth(c.parent, byId, seen) : 0;
}

export interface DropContainerBox {
  id: string;
  outer_rect: { x: number; y: number; w: number; h: number };
  depth?: number;
}

/**
 * Computes visual drop-target container highlight for UI feedback only.
 * Rust backend validator remains the sole authority for AWS scope & cycle checks.
 */
export function findDropTargetContainer(
  nodeRect: { x: number; y: number; w: number; h: number },
  containers: readonly DropContainerBox[]
): string | null {
  const cx = nodeRect.x + nodeRect.w / 2;
  const cy = nodeRect.y + nodeRect.h / 2;
  let best: DropContainerBox | null = null;
  for (const c of containers) {
    const r = c.outer_rect;
    if (cx < r.x || cx > r.x + r.w || cy < r.y || cy > r.y + r.h) continue;
    if (!best) {
      best = c;
      continue;
    }
    const dBest = best.depth ?? 0;
    const dCur = c.depth ?? 0;
    const areaBest = best.outer_rect.w * best.outer_rect.h;
    const areaCur = r.w * r.h;
    if (dCur > dBest || (dCur === dBest && areaCur < areaBest)) {
      best = c;
    }
  }
  return best?.id ?? null;
}

const STYLE_KINDS: ReadonlyArray<readonly [string[], string, string, string?, boolean?]> = [
  [["aws_cloud", "cloud"], "p2a-ck-cloud", "AWS Cloud", "p2a-cloud-badge"],
  [["region"], "p2a-ck-region", "Region"],
  [["vpc"], "p2a-ck-vpc", "VPC"],
  [["public_subnet"], "p2a-ck-pub", "Public Subnet"],
  [["private_subnet", "subnet"], "p2a-ck-priv", "Private Subnet"],
  [["availability_zone", "az"], "p2a-ck-az", "AZ"],
  [["security_group"], "p2a-ck-sg", "Security Group"],
  [["component_group", "custom", "generic_group"], "p2a-ck-grp", "Group", undefined, true]
];

export function getContainerStyle(kind: string, isDark: boolean): ContainerStyleSpec {
  const k = kind.toLowerCase();
  const defaultBadgeBg = isDark ? "p2a-badge-dark" : "p2a-badge-light";
  for (const [keys, cls, badge, badgeBg, minimalHeader] of STYLE_KINDS) {
    if (keys.some((key) => (key.length <= 5 && key !== "vpc" ? k === key || k.includes(key) : k.includes(key)))) {
      return { cls, badge, badgeBg: badgeBg ?? defaultBadgeBg, minimalHeader };
    }
  }
  return { cls: "p2a-ck-def", badge: kind.replace(/_/g, " "), badgeBg: defaultBadgeBg };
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
export function lookupServiceDescription(slug: string, label: string, idx?: ReadonlyMap<string, CatalogServiceMetadata> | null): string {
  if (idx?.size) {
    const low = slug.toLowerCase(), norm = low.replace(/_/g, "-");
    const hit = idx.get(low) ?? idx.get(norm) ?? idx.get(label.trim().toLowerCase());
    if (hit?.description) return hit.description;
    for (const [k, m] of idx) if (m.description && (norm.includes(k) || k.includes(norm))) return m.description;
  }
  return `AWS ${label.trim() || slug.replace(/[-_]+/g, " ")} component.`;
}
