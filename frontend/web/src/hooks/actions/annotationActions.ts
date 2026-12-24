import type { AnnotationKind, EdgeRoutingStyleValue } from "../../api/types";
import { buildSetEdgeRoutingStyleLayoutPatch } from "../../canvas/patches/edgeWaypointBuilder";
import {
  buildAddAnnotationTopologyPatch,
  buildUpdateAnnotationTopologyPatch
} from "../../canvas/patches/topologyPatchBuilder";
import {
  applyMutationCommit,
  execLayoutMutation,
  execTopologyMutation,
  pickPage,
  type MutationExecCtx
} from "./canvasMutationActions";
import { ensureActiveBlankDoc } from "./documentMutationActions";
import type { LatestDocSnapshot } from "../document/useWorkspaceDocs";

const DEFAULT_ANNOTATION_TEXT: Record<AnnotationKind, string> = {
  note: "Architecture note",
  callout: "Important callout",
  legend:
    "LEGEND\nVPC / Subnet: Network Boundary\nSolid Line: Sync HTTPS / API\nDashed Line: Async Event / Queue\nRed Border: Security / WAF Control"
};

function allocateAnnotationId(cur: LatestDocSnapshot, kind: AnnotationKind): string {
  const page = pickPage(cur.doc, cur.pageId);
  const used = new Set<string>([
    ...(page?.topology?.containers ?? []).map((c) => c.id),
    ...(page?.topology?.nodes ?? []).map((n) => n.id),
    ...(page?.topology?.edges ?? []).map((e) => e.id),
    ...(page?.topology?.annotations ?? []).map((a) => a.id)
  ]);
  let idx = 1;
  while (used.has(`${kind}_${idx}`)) idx += 1;
  return `${kind}_${idx}`;
}

export async function execSetEdgeRoutingStyle(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  edgeId: string,
  routingStyle: EdgeRoutingStyleValue | null
) {
  if (!cur.doc) return;
  const existing = pickPage(cur.doc, cur.pageId)?.layout_overrides?.edges?.[edgeId];
  await execLayoutMutation(ctx, cur, {
    payload: buildSetEdgeRoutingStyleLayoutPatch(
      cur.pageId,
      cur.revision,
      cur.fullFp,
      edgeId,
      routingStyle,
      existing
    ),
    successMsg: routingStyle
      ? `Updated route style for "${edgeId}" to ${routingStyle}.`
      : `Reset route style for "${edgeId}" to page default.`
  });
}

export async function execAddAnnotation(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  kind: AnnotationKind,
  text?: string
) {
  const target = cur.docId && cur.doc ? cur : await ensureActiveBlankDoc(ctx);
  const id = allocateAnnotationId(target, kind);
  const payload = buildAddAnnotationTopologyPatch(target.pageId, target.revision, target.topoFp, {
    id,
    kind,
    text: text?.trim() || DEFAULT_ANNOTATION_TEXT[kind]
  });
  const res = await ctx.api.applyTopologyPatch(target.docId, payload);
  await applyMutationCommit(ctx, target, res, `Added ${kind} "${id}".`, {
    select: { type: "annotation", id },
    fit: true
  });
}

export async function execUpdateAnnotation(
  ctx: MutationExecCtx,
  cur: LatestDocSnapshot,
  annotationId: string,
  changes: {
    kind?: AnnotationKind;
    text?: string;
    attach_to?: string | null;
    parent?: string | null;
  }
) {
  await execTopologyMutation(ctx, cur, {
    payload: buildUpdateAnnotationTopologyPatch(
      cur.pageId,
      cur.revision,
      cur.topoFp,
      annotationId,
      changes
    ),
    successMsg: `Saved annotation "${annotationId}".`
  });
}
