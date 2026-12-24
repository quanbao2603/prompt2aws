/**
 * Pure helpers for Drift Workbench UI: sample sources, formatting, workspace file sorting,
 * visual operation summaries, and 1-click node/container match-linking patch builders.
 */

import type {
  ArchitectureDocument,
  DriftMatchSuggestion,
  TopologyPatchRequestPayload,
  WorkspaceIacFileEntry
} from "../../../api/types";

export type UiIacKind = "terraform" | "tfjson" | "cloudformation";

export const SAMPLE_TF = `resource "aws_s3_bucket" "app_data" {\n  bucket = "prod-app-data"\n}`;
export const SAMPLE_CFN = `AWSTemplateFormatVersion: '2010-09-09'\nResources:\n  AppDataBucket:\n    Type: AWS::S3::Bucket`;

export function inferIacKind(name: string): UiIacKind {
  const lower = name.toLowerCase();
  if (lower.endsWith(".json")) return "tfjson";
  if (lower.endsWith(".yaml") || lower.endsWith(".yml")) return "cloudformation";
  return "terraform";
}

export function normalizeUiIacKind(raw?: string | null): UiIacKind {
  const v = (raw ?? "").trim().toLowerCase();
  if (!v || v === "terraform" || v === "terraform_hcl" || v === "terraform_source" || v === "hcl") {
    return "terraform";
  }
  if (v.includes("json") || v.includes("state")) return "tfjson";
  if (v.includes("cloudformation") || v === "cfn") return "cloudformation";
  return "terraform";
}

export function isDiagramToIacSupported(sourceKind?: string | null): boolean {
  const v = (sourceKind ?? "").trim().toLowerCase();
  return v === "terraform" || v === "terraform_hcl" || v === "terraform_source" || v === "hcl";
}

export function entryPath(f: WorkspaceIacFileEntry): string {
  return f.rel_path ?? f.relative_path ?? "";
}

function pathPriority(relPath: string): number {
  const lower = relPath.toLowerCase();
  if (lower.startsWith("artifacts/") || lower.includes("/artifacts/")) return 3;
  if (lower.startsWith("fixtures/") || lower.startsWith("documents/") || lower.startsWith("docs/")) return 2;
  if (lower.endsWith(".tf") || lower.endsWith(".tfvars")) return 0;
  return 1;
}

export function sortWorkspaceIacFiles(files: WorkspaceIacFileEntry[]): WorkspaceIacFileEntry[] {
  return [...files].sort((a, b) => {
    const pa = pathPriority(entryPath(a));
    const pb = pathPriority(entryPath(b));
    if (pa !== pb) return pa - pb;
    return entryPath(a).localeCompare(entryPath(b));
  });
}

export function resolvePreviewTargetPaths(baseFiles: string[] | undefined, targetPath: string): string[] {
  if (!baseFiles?.length) return [];
  const trimmed = targetPath.trim().replace(/\\/g, "/").replace(/^\/+|\/+$/g, "");
  const isTf = trimmed.toLowerCase().endsWith(".tf");
  const leaf = isTf ? trimmed.split("/").pop() ?? "" : "";
  const customMain = isTf && leaf !== "" && leaf !== "main.tf";
  const prefix = isTf ? (trimmed.includes("/") ? trimmed.slice(0, trimmed.lastIndexOf("/")) : "") : trimmed;
  return baseFiles.map((fname) => {
    if (fname === "main.tf" && customMain) return trimmed;
    return prefix ? `${prefix}/${fname}` : fname;
  });
}

export interface VisualOpSummary {
  badge: string;
  tone: "add" | "update" | "edge" | "warn";
  title: string;
  subtitle: string;
}

export function summarizeTopologyOperation(op: unknown): VisualOpSummary {
  const rec = (op && typeof op === "object" ? op : {}) as Record<string, unknown>;
  const kind = String(rec.op ?? "unknown");
  if (kind === "add_container") {
    const c = (rec.container ?? {}) as Record<string, unknown>;
    return {
      badge: "+ Container",
      tone: "add",
      title: String(c.label ?? c.id ?? "Container"),
      subtitle: `${String(c.kind ?? "container")} · id: ${String(c.id ?? "")}${c.parent ? ` · inside ${String(c.parent)}` : ""}`
    };
  }
  if (kind === "update_container") {
    return {
      badge: "~ Update",
      tone: "update",
      title: String(rec.id ?? "Container"),
      subtitle: "Update semantic metadata / settings"
    };
  }
  if (kind === "add_node") {
    const n = (rec.node ?? {}) as Record<string, unknown>;
    return {
      badge: "+ Service",
      tone: "add",
      title: String(n.label ?? n.id ?? "Node"),
      subtitle: `${String(n.id ?? "")}${n.parent ? ` · in ${String(n.parent)}` : ""}`
    };
  }
  if (kind === "update_node") {
    return {
      badge: "~ Update",
      tone: "update",
      title: String(rec.id ?? "Node"),
      subtitle: "Sync semantic properties from source"
    };
  }
  if (kind === "add_edge") {
    const e = (rec.edge ?? {}) as Record<string, unknown>;
    return {
      badge: "+ Connection",
      tone: "edge",
      title: `${String(e.from ?? "?")} → ${String(e.to ?? "?")}`,
      subtitle: `${String(e.relation ?? "traffic")}${e.label ? ` · ${String(e.label)}` : ""}`
    };
  }
  return {
    badge: kind.replace(/_/g, " "),
    tone: "warn",
    title: String(rec.id ?? "Operation"),
    subtitle: "Semantic topology update"
  };
}

export interface LinkTargetInput {
  element_id: string;
  is_container: boolean;
  source_resource_type: string;
  suggested_terraform_address?: string | null;
  suggested_arn?: string | null;
  suggested_cfn_logical_id?: string | null;
}

export function suggestionToLinkInput(s: DriftMatchSuggestion): LinkTargetInput {
  return {
    element_id: s.diagram_element_id,
    is_container: s.is_container,
    source_resource_type: s.source_resource_type,
    suggested_terraform_address: s.suggested_terraform_address,
    suggested_arn: s.suggested_arn,
    suggested_cfn_logical_id: s.suggested_cfn_logical_id
  };
}

function findOwningPage(doc: ArchitectureDocument, elementId: string | undefined) {
  if (!elementId) return undefined;
  return doc.pages.find(
    (p) =>
      p.topology.nodes.some((n) => n.id === elementId) ||
      p.topology.containers.some((c) => c.id === elementId)
  );
}

function resolveOwningPageId(
  doc: ArchitectureDocument,
  links: LinkTargetInput[],
  preferredPageId?: string
): string {
  if (preferredPageId && doc.pages.some((p) => p.id === preferredPageId)) {
    return preferredPageId;
  }
  return findOwningPage(doc, links[0]?.element_id)?.id ?? doc.pages[0]?.id ?? "page_main";
}

export function groupLinksByPage(
  doc: ArchitectureDocument,
  links: LinkTargetInput[],
  preferredPageId?: string
): Array<{ pageId: string; links: LinkTargetInput[] }> {
  if (preferredPageId && doc.pages.some((p) => p.id === preferredPageId)) {
    return links.length > 0 ? [{ pageId: preferredPageId, links }] : [];
  }
  const buckets = new Map<string, LinkTargetInput[]>();
  for (const link of links) {
    const pid = findOwningPage(doc, link.element_id)?.id ?? doc.pages[0]?.id ?? "page_main";
    const list = buckets.get(pid);
    if (list) list.push(link);
    else buckets.set(pid, [link]);
  }
  return [...buckets.entries()].map(([pageId, pageLinks]) => ({ pageId, links: pageLinks }));
}

export function buildLinkMatchesPatch(
  doc: ArchitectureDocument,
  baseFp: string,
  links: LinkTargetInput[],
  preferredPageId?: string
): TopologyPatchRequestPayload {
  const targetPageId = resolveOwningPageId(doc, links, preferredPageId);
  const page = doc.pages.find((p) => p.id === targetPageId) ?? doc.pages[0];
  const containersById = new Map((page?.topology.containers ?? []).map((c) => [c.id, c]));
  const nodesById = new Map((page?.topology.nodes ?? []).map((n) => [n.id, n]));
  const operations: TopologyPatchRequestPayload["patch"]["operations"] = [];

  for (const link of links) {
    const addr = (link.suggested_terraform_address ?? "").trim();
    const dotIdx = addr.indexOf(".");
    const tfType = dotIdx > 0 ? addr.slice(0, dotIdx) : undefined;
    const tfName = dotIdx > 0 ? addr.slice(dotIdx + 1) : undefined;
    const metadata: Record<string, unknown> = { source_resource_type: link.source_resource_type };
    if (addr) metadata.terraform_address = addr;
    if (link.suggested_cfn_logical_id) metadata.cfn_logical_id = link.suggested_cfn_logical_id;
    if (link.suggested_arn) metadata.arn = link.suggested_arn;

    const iacSlot =
      tfType || tfName
        ? { resource_type: tfType ?? null, resource_name: tfName ?? null }
        : undefined;
    const arn = (link.suggested_arn ?? "").trim();

    if (link.is_container) {
      const cur = containersById.get(link.element_id);
      if (!cur) continue;
      const iacMerged = iacSlot
        ? { ...(cur.iac ?? {}), ...iacSlot, custom_args: { ...(cur.iac?.custom_args ?? {}) } }
        : undefined;
      const awsRefSource =
        (cur.aws_ref?.source as "manual" | "aws_discovery" | "ministack" | undefined) ?? "aws_discovery";
      const awsRefMerged = arn
        ? {
            arn,
            resource_id: arn.split(":").pop() ?? null,
            region: cur.aws_ref?.region ?? null,
            source: awsRefSource
          }
        : undefined;
      operations.push({
        op: "update_container",
        id: link.element_id,
        changes: {
          metadata: { ...cur.metadata, ...metadata },
          ...(iacMerged ? { iac: iacMerged } : {}),
          ...(awsRefMerged ? { aws_ref: awsRefMerged } : {})
        }
      });
    } else {
      const cur = nodesById.get(link.element_id);
      if (!cur) continue;
      const iacMerged = iacSlot
        ? { ...(cur.iac ?? {}), ...iacSlot, custom_args: { ...(cur.iac?.custom_args ?? {}) } }
        : undefined;
      const awsRefSource =
        (cur.aws_ref?.source as "manual" | "aws_discovery" | "ministack" | undefined) ?? "aws_discovery";
      const awsRefMerged = arn
        ? {
            arn,
            resource_id: arn.split(":").pop() ?? null,
            region: cur.aws_ref?.region ?? null,
            source: awsRefSource
          }
        : undefined;
      operations.push({
        op: "update_node",
        id: link.element_id,
        changes: {
          metadata: { ...cur.metadata, ...metadata },
          ...(iacMerged ? { iac: iacMerged } : {}),
          ...(awsRefMerged ? { aws_ref: awsRefMerged } : {})
        }
      });
    }
  }

  return {
    expected_document_revision: doc.document_revision,
    patch: {
      patch_kind: "topology",
      patch_version: 1,
      target_page_id: page?.id ?? targetPageId,
      base_topology_fingerprint: baseFp,
      summary: `Link ${operations.length} diagram element(s) to external IaC/cloud identity`,
      source: { actor: "canvas", request_id: `link-${Date.now()}` },
      operations
    }
  };
}
