/**
 * Pure view-model formatting helpers for AI proposals inside `ai-drawer` (`S4-4`).
 */

import type { AiProposalDto } from "../../api/types";

export function formatProposalChatSummary(proposal: AiProposalDto): string {
  const d = proposal.diff;
  const summary = d?.patch_summary ?? d?.summary ?? `Proposal ${proposal.status}`;
  const counts = [
    [d?.added_nodes?.length, "n"],
    [d?.added_containers?.length, "c"],
    [d?.added_edges?.length, "e"]
  ]
    .map(([n, k]) => (n ? `+${n}${k}` : ""))
    .filter(Boolean);
  return `${summary}${counts.length ? ` (${counts.join(", ")})` : ""} · ${proposal.rounds_used}r`;
}
