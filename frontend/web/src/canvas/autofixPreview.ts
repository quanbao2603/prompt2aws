import { ApiClientError, isAlreadyDecidedProposalError, type AiApiPort } from "../api/client";
import type { AiProposalDto, FindingAutoFixPreview } from "../api/types";
import type { PreviewDiffSets } from "./layoutAdapter";

export const formatAutofixDelta = (d: number) =>
  !Number.isFinite(d) || Math.abs(d) < 0.005
    ? "$0.00/mo"
    : `${d > 0 ? "+" : "-"}$${Math.abs(d).toFixed(2)}/mo`;

const DIFF_KEY_MAP: Record<string, keyof PreviewDiffSets> = {
  add_node: "addedNodes",
  update_node: "updatedNodes",
  move_node_parent: "updatedNodes",
  delete_node: "deletedNodes",
  add_container: "addedContainers",
  update_container: "updatedContainers",
  delete_container: "deletedContainers",
  add_edge: "addedEdges",
  update_edge: "updatedEdges",
  delete_edge: "deletedEdges"
};

export function buildAutofixDiff(preview: FindingAutoFixPreview): PreviewDiffSets {
  const s = () => new Set<string>();
  const diff: Record<keyof PreviewDiffSets, Set<string>> = {
    addedNodes: s(),
    updatedNodes: s(),
    deletedNodes: s(),
    addedContainers: s(),
    updatedContainers: s(),
    deletedContainers: s(),
    addedEdges: s(),
    updatedEdges: s(),
    deletedEdges: s()
  };
  for (const op of preview.auto_fix.patch.operations ?? []) {
    const k = DIFF_KEY_MAP[String(op.op ?? "")];
    const id =
      (typeof op.id === "string" && op.id) ||
      (op.node as { id?: string } | undefined)?.id ||
      (op.container as { id?: string } | undefined)?.id ||
      (op.edge as { id?: string } | undefined)?.id;
    if (k && id) diff[k].add(id);
  }
  return diff;
}

export function toAutofixCommitProposal(
  p: FindingAutoFixPreview,
  activeDocId: string,
  revision: number,
  topoFp: string
): AiProposalDto {
  if (p.proposal) {
    return {
      ...p.proposal,
      proposal_id: p.proposal.proposal_id || p.proposal_id || "",
      document_id:
        p.proposal.document_id ?? p.document_id ?? p.proposal.provenance?.document_id ?? activeDocId
    };
  }
  const docId = p.document_id ?? p.proposed_document.meta.id ?? activeDocId;
  return {
    proposal_id: p.proposal_id ?? `autofix_${p.auto_fix.finding_id}`,
    document_id: docId,
    status: "ready_for_approval",
    rounds_used: 1,
    requires_approval: true,
    committed: false,
    proposed_document: p.proposed_document,
    preview_layout: p.after_layout?.layouts?.[0] ?? null,
    provenance: {
      document_id: docId,
      base_document_revision: p.document_revision ?? p.auto_fix.patch.document_revision ?? revision,
      base_topology_fingerprint:
        p.auto_fix.patch.base_topology_fingerprint || p.edit_gate_fingerprint || topoFp,
      provider_id: "p2a-well-architected",
      model_id: p.auto_fix.rule_id
    }
  };
}

export async function commitAutofixPreview(
  api: AiApiPort,
  preview: FindingAutoFixPreview,
  docId: string,
  revision: number,
  topoFp: string
) {
  const dto = toAutofixCommitProposal(preview, docId, revision, topoFp);
  try {
    return await api.commitAiProposal(dto.document_id ?? dto.provenance.document_id ?? docId, dto);
  } catch (err) {
    if (isAlreadyDecidedProposalError(err)) {
      throw new ApiClientError(err.status, err.code, "Proposal was already committed/decided.");
    }
    throw err;
  }
}
