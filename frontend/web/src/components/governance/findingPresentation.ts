/**
 * Pure presentation, classification, filtering, and safe-URL helpers for
 * Well-Architected & Guardrail findings (SRP; zero React/DOM dependencies).
 */

import type { ArchitectureFinding } from "../../api/types";

export type FindingsViewTab = "actionable" | "checklist" | "resolved";

export interface FindingsFilterCriteria {
  severity: string;
  pillar: string;
  status: string;
  autofixOnly: boolean;
}

export interface PartitionedFindings {
  actionable: ArchitectureFinding[];
  checklist: ArchitectureFinding[];
  resolved: ArchitectureFinding[];
  pillars: string[];
}

export interface FindingBadgeModel {
  isUnknown: boolean;
  pillarLabel: string;
  severityLabel: string | null;
  severityClassName: string;
  statusLabel: string;
  statusClassName: string;
  statusTitle?: string;
  docUrl: string | null;
  sourceLabel: string | null;
  sourceClassName: string;
}

const OFFICIAL_AWS_DOCS_PREFIX = "https://docs.aws.amazon.com/";
const UNKNOWN_STATUS_TITLE =
  "Unverified design-time metadata check — set node posture or import IaC/AWS configuration to verify.";

export function isOfficialAwsDocUrl(url?: string | null): url is string {
  if (typeof url !== "string") return false;
  const trimmed = url.trim();
  if (!trimmed.startsWith(OFFICIAL_AWS_DOCS_PREFIX)) return false;
  try {
    const parsed = new URL(trimmed);
    return (
      parsed.protocol === "https:" &&
      parsed.hostname === "docs.aws.amazon.com" &&
      parsed.port === "" &&
      parsed.username === "" &&
      parsed.password === ""
    );
  } catch {
    return false;
  }
}

export const isSafeAwsDocUrl = isOfficialAwsDocUrl;

export function resolveDisplaySeverity(finding: ArchitectureFinding): string | null {
  if (finding.status === "unknown") {
    const candidate = finding.rule_default_severity ?? finding.severity;
    return candidate && candidate !== "unknown" ? candidate : null;
  }
  return finding.severity || null;
}

export function resolveFindingBadges(finding: ArchitectureFinding): FindingBadgeModel {
  const isUnknown = finding.status === "unknown";
  const severityLabel = resolveDisplaySeverity(finding);
  const severityClassName =
    severityLabel === "critical" || severityLabel === "high"
      ? "p2a-badge-danger"
      : severityLabel === "unknown"
        ? "p2a-bdr p2a-bg-ch p2a-sub"
        : "p2a-btn-accent";
  const rawDocUrl = finding.authority?.aws_doc_url;
  const docUrl = isOfficialAwsDocUrl(rawDocUrl) ? rawDocUrl.trim() : null;

  const sourceLabel = finding.source === "aws_security_hub" ? "AWS Security Hub" : finding.source === "aws_config" ? "AWS Config" : finding.source === "aws_well_architected_tool" ? "AWS WA Tool" : null;
  return {
    isUnknown,
    sourceLabel,
    sourceClassName: "p2a-chip border p2a-bdr p2a-muted",
    pillarLabel: finding.pillar.replace(/_/g, " "),
    severityLabel,
    severityClassName,
    statusLabel: isUnknown ? "NEEDS CONFIG" : finding.status === "resolved" ? "RESOLVED" : finding.status.replace(/_/g, " "),
    statusClassName: finding.status === "resolved" ? "p2a-badge-success" : isUnknown
      ? "p2a-bdr p2a-bg-ch p2a-sub"
      : "p2a-bdr p2a-muted",
    statusTitle: isUnknown ? UNKNOWN_STATUS_TITLE : undefined,
    docUrl
  };
}

export function formatAutofixCostDelta(delta: number): string {
  if (!Number.isFinite(delta) || Math.abs(delta) < 0.005) return "$0.00/mo";
  const sign = delta > 0 ? "+" : "-";
  return `${sign}$${Math.abs(delta).toFixed(2)}/mo`;
}

export function partitionFindings(findings: readonly ArchitectureFinding[]): PartitionedFindings {
  const actionable: ArchitectureFinding[] = [];
  const checklist: ArchitectureFinding[] = [];
  const resolved: ArchitectureFinding[] = [];
  const pillarSet = new Set<string>();
  for (const finding of findings) {
    pillarSet.add(finding.pillar);
    if (finding.status === "unknown") checklist.push(finding);
    else if (finding.status === "resolved") resolved.push(finding);
    else actionable.push(finding);
  }
  return { actionable, checklist, resolved, pillars: Array.from(pillarSet) };
}

export function resolveEffectiveFindingsTab(
  viewTab: FindingsViewTab,
  statusFilter: string,
  sevFilter: string
): FindingsViewTab {
  if (statusFilter === "unknown" || sevFilter === "unknown") return "checklist";
  return statusFilter === "resolved" ? "resolved" : viewTab;
}

export function reconcileFiltersForTab(
  tab: FindingsViewTab,
  statusFilter: string,
  sevFilter: string
): { statusFilter: string; sevFilter: string } {
  let nextStatus = statusFilter;
  let nextSev = sevFilter;
  if (tab === "actionable") {
    if (nextStatus === "unknown" || nextStatus === "resolved") nextStatus = "all";
    if (nextSev === "unknown") nextSev = "all";
  } else if (tab === "resolved") {
    if (nextStatus !== "resolved") nextStatus = "all";
    if (nextSev === "unknown") nextSev = "all";
  } else if (nextStatus === "open" || nextStatus === "waived" || nextStatus === "resolved") {
    nextStatus = "all";
  }
  return { statusFilter: nextStatus, sevFilter: nextSev };
}

export function filterFindingsBucket(
  bucket: readonly ArchitectureFinding[],
  criteria: FindingsFilterCriteria
): ArchitectureFinding[] {
  return bucket.filter((finding) => {
    const sevMatch =
      criteria.severity === "all" ||
      finding.severity === criteria.severity ||
      (finding.status === "unknown" && finding.rule_default_severity === criteria.severity);
    return (
      sevMatch &&
      (criteria.pillar === "all" || finding.pillar === criteria.pillar) &&
      (criteria.status === "all" || finding.status === criteria.status) &&
      (!criteria.autofixOnly || Boolean(finding.autofix_available))
    );
  });
}
