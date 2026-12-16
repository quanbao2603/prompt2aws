import type { ArchitectureFinding } from "../../api/types";

export interface WaiverPresetDraft {
  waiver_id?: string;
  finding_id: string;
  reason: string;
  owner: string;
  days: number;
  approved_by: string;
}

export const WAIVER_DEFAULTS = {
  days: 30,
  minDays: 1,
  maxDays: 3650,
  approvedBy: "web_user"
} as const;

export const FINDING_AI_PATCH_PRESET = {
  id: "well_architected_finding_patch_v1",
  emptyAffectedLabel: "none",
  formatHeader: (f: Pick<ArchitectureFinding, "rule_id" | "severity" | "pillar" | "title">) =>
    `Fix Well-Architected finding [${f.rule_id}] (${f.severity.toUpperCase()} / ${f.pillar}): ${f.title}.`
} as const;

export function buildFindingAiPatchPrompt(f: ArchitectureFinding): string {
  const affected = f.affected_ids.length
    ? f.affected_ids.join(", ")
    : FINDING_AI_PATCH_PRESET.emptyAffectedLabel;
  const steps = f.remediation.map((r) => r.step.trim()).filter(Boolean).join("; ");
  return [
    FINDING_AI_PATCH_PRESET.formatHeader(f),
    `Affected: ${affected}.`,
    f.rationale && `Issue: ${f.rationale}`,
    steps && `Remediation: ${steps}`
  ]
    .filter(Boolean)
    .join("\n");
}

export function createDefaultWaiverDraft(findingId: string): WaiverPresetDraft {
  return {
    finding_id: findingId,
    reason: "",
    owner: "",
    days: WAIVER_DEFAULTS.days,
    approved_by: WAIVER_DEFAULTS.approvedBy
  };
}
