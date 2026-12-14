#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

export const PR_COMMENT_MARKER = "<!-- prompt2aws-review-summary -->";
export const LEGACY_PR_COMMENT_MARKER = "<!-- prompt2aws-pr-review -->";
const MAX_FINDING_ROWS = 20;
const MAX_DRIFT_ROWS = 20;

const SECRET_PATTERNS = [
  [/-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])(?:AKIA|ASIA|AROA|AIDA)[0-9A-Z]{16}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{20,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])github_pat_[A-Za-z0-9_]{20,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])sk-(?:ant-|proj-)?[A-Za-z0-9_-]{16,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])AIza[0-9A-Za-z_-]{20,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])xox[baprs]-[A-Za-z0-9-]{10,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [/(?<![A-Za-z0-9])(Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{8,}/gi, "$1 [REDACTED]"],
  [/(?<![A-Za-z0-9])eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}(?![A-Za-z0-9])/g, "[REDACTED]"],
  [
    /(?<![A-Za-z0-9])(aws_secret_access_key|aws_session_token|api_key|apikey|client_secret|private_key|access_token|refresh_token|password|passwd|secret|authorization|token)(?![A-Za-z0-9])(\s*[:=]\s*)(['"]?)[^\s,'";\r\n]{6,}\3/gi,
    "$1$2[REDACTED]",
  ],
];

export function redactSecrets(input) {
  let out = String(input ?? "");
  for (const [re, replacement] of SECRET_PATTERNS) {
    out = out.replace(re, replacement);
  }
  return out;
}

export function escapeMarkdown(input) {
  const redacted = redactSecrets(input)
    .replace(/[\u0000-\u001f\u007f]+/g, " ")
    .trim();
  return redacted
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/([\\`*_[\]()|#~!])/g, "\\$1");
}

export function assertConfinedPath(targetPath, baseDir = process.cwd()) {
  if (typeof targetPath !== "string" || targetPath.trim() === "") {
    throw new Error("Path must be a non-empty string");
  }
  if (targetPath.includes("\0")) {
    throw new Error("Path contains null byte");
  }
  if (/(^|[\\/])\.\.([\\/]|$)/.test(targetPath)) {
    throw new Error(`Path traversal rejected: ${targetPath}`);
  }
  const resolvedBase = path.resolve(baseDir);
  const resolvedTarget = path.resolve(resolvedBase, targetPath);
  const rel = path.relative(resolvedBase, resolvedTarget);
  if (rel.startsWith("..") || path.isAbsolute(rel)) {
    throw new Error(`Path escapes workspace root: ${targetPath}`);
  }
  return resolvedTarget;
}

export function computeWellArchitectedScore(findings = [], summary = {}) {
  const weights = { critical: 25, high: 15, medium: 7, low: 2, info: 0, unknown: 3 };
  let deduction = 0;
  const active = Array.isArray(findings)
    ? findings.filter((f) => f && (f.status === "open" || f.status === "unknown"))
    : [];
  if (active.length > 0) {
    for (const f of active) {
      const key = String(f.severity ?? "unknown").toLowerCase();
      deduction += weights[key] ?? 5;
    }
  } else if (summary && (Number(summary.open_count) > 0 || Number(summary.unknown_count) > 0)) {
    deduction = Number(summary.open_count || 0) * 10 + Number(summary.unknown_count || 0) * 3;
  }
  return Math.max(0, Math.min(100, 100 - deduction));
}

function fmtUsd(val) {
  return typeof val === "number" && Number.isFinite(val) ? `$${val.toFixed(2)}` : "N/A";
}

function formatBudgetLine(estUsd, minUsd, maxUsd, budgetUsd) {
  const estStr = fmtUsd(estUsd);
  const rangeStr =
    typeof minUsd === "number" && typeof maxUsd === "number"
      ? ` (range ${fmtUsd(minUsd)} - ${fmtUsd(maxUsd)})`
      : "";
  if (typeof budgetUsd !== "number" || !Number.isFinite(budgetUsd)) {
    return `${estStr}/mo${rangeStr} (no budget set)`;
  }
  if (typeof estUsd !== "number" || !Number.isFinite(estUsd)) {
    return `N/A vs ${fmtUsd(budgetUsd)}/mo budget`;
  }
  if (estUsd > budgetUsd) {
    const over = estUsd - budgetUsd;
    return `${estStr}/mo vs ${fmtUsd(budgetUsd)}/mo — **EXCEEDED** by ${fmtUsd(over)}`;
  }
  return `${estStr}/mo vs ${fmtUsd(budgetUsd)}/mo — Within budget`;
}

export function renderPrReviewComment(input) {
  const {
    diagramPath = "",
    iacPath = "",
    iacKind = "terraform",
    budgetUsd = null,
    strictGuardrails = true,
    reviewBundle = null,
    guardrailsReport = null,
    driftReport = null,
  } = input ?? {};

  const review = guardrailsReport ?? reviewBundle?.review ?? {};
  const pricing = reviewBundle?.pricing ?? {};
  const summary = review.summary ?? {};
  const findings = Array.isArray(review.findings) ? review.findings : [];
  const guardrailPassed =
    typeof guardrailsReport?.guardrail_passed === "boolean"
      ? guardrailsReport.guardrail_passed
      : Boolean(review.guardrail_passed);
  const statusLabel = guardrailPassed ? "PASS" : "BLOCKED";
  const score = computeWellArchitectedScore(findings, summary);

  const openCount = Number(summary.open_count ?? findings.filter((f) => f?.status === "open").length);
  const unknownCount = Number(summary.unknown_count ?? findings.filter((f) => f?.status === "unknown").length);
  const waivedCount = Number(summary.waived_count ?? 0);
  const blockingCount = Number(summary.blocking_guardrails ?? 0);

  const lines = [
    PR_COMMENT_MARKER,
    "## prompt2aws Architecture Review",
    "",
    `- **Diagram:** \`${escapeMarkdown(diagramPath || "unknown")}\``,
    iacPath
      ? `- **IaC Source:** \`${escapeMarkdown(iacPath)}\` (${escapeMarkdown(iacKind)})`
      : "- **IaC Source:** None (diagram-only review)",
    "",
    "| Metric | Value |",
    "|---|---|",
    `| **Guardrail Status** | **${statusLabel}** (${strictGuardrails ? "strict" : "standard"}) |`,
    `| **Well-Architected Score** | **${score}/100** |`,
    `| **Monthly Cost vs Budget** | ${formatBudgetLine(pricing.total_monthly_usd_est, pricing.total_monthly_usd_min, pricing.total_monthly_usd_max, budgetUsd)} |`,
    `| **Findings** | open: ${openCount} · unknown: ${unknownCount} · waived: ${waivedCount} · blocking: ${blockingCount} |`,
    "",
  ];

  const unpriced = Array.isArray(pricing.unpriced_node_ids) ? pricing.unpriced_node_ids : [];
  if (unpriced.length > 0) {
    lines.push(`> Unpriced node IDs (${unpriced.length}): ${unpriced.slice(0, 10).map(escapeMarkdown).join(", ")}`, "");
  }

  lines.push("### Well-Architected & Guardrail Findings", "");
  const displayFindings = findings.filter((f) => f && f.status !== "resolved" && f.status !== "not_applicable");
  if (displayFindings.length === 0) {
    lines.push("No open Well-Architected or guardrail findings.", "");
  } else {
    lines.push("| Rule | Pillar | Severity | Status | Title | Affected |", "|---|---|---|---|---|---|");
    for (const f of displayFindings.slice(0, MAX_FINDING_ROWS)) {
      const affected = Array.isArray(f.affected_ids) && f.affected_ids.length > 0
        ? f.affected_ids.slice(0, 4).map(escapeMarkdown).join(", ")
        : "-";
      lines.push(
        `| ${escapeMarkdown(f.rule_id)} | ${escapeMarkdown(f.pillar)} | ${escapeMarkdown(f.severity)} | ${escapeMarkdown(f.status)} | ${escapeMarkdown(f.title)} | ${affected} |`
      );
    }
    if (displayFindings.length > MAX_FINDING_ROWS) {
      lines.push("", `_Showing ${MAX_FINDING_ROWS} of ${displayFindings.length} findings._`);
    }
    lines.push("");
  }

  lines.push("### IaC Drift & Stale Candidates", "");
  if (!iacPath) {
    lines.push("IaC drift check skipped (no `iac_path` provided).", "");
  } else if (!driftReport) {
    lines.push("IaC drift report not available.", "");
  } else {
    const items = Array.isArray(driftReport.items) ? driftReport.items : [];
    const stale = Array.isArray(driftReport.stale_candidates) ? driftReport.stale_candidates : [];
    lines.push(
      `- **Policy:** \`${escapeMarkdown(driftReport.policy ?? "manual_approval_merge")}\` · **In Sync:** ${Number(driftReport.in_sync_count ?? 0)} · **Drift Items:** ${items.length} · **Stale Candidates:** ${stale.length} · **Requires Approval:** ${Boolean(driftReport.requires_approval)}`,
      ""
    );
    if (items.length > 0) {
      lines.push("| Kind | Identity | Type | Stale | Recommended Action |", "|---|---|---|---|---|");
      for (const item of items.slice(0, MAX_DRIFT_ROWS)) {
        lines.push(
          `| ${escapeMarkdown(item.kind)} | ${escapeMarkdown(item.identity_key)} | ${escapeMarkdown(item.resource_type)} | ${item.stale_candidate ? "yes" : "no"} | ${escapeMarkdown(item.recommended_action)} |`
        );
      }
      if (items.length > MAX_DRIFT_ROWS) {
        lines.push("", `_Showing ${MAX_DRIFT_ROWS} of ${items.length} drift items._`);
      }
      lines.push("");
    }
    if (stale.length > 0) {
      lines.push("#### Stale Candidates (Preserved — Manual Approval Required)", "");
      for (const s of stale.slice(0, MAX_DRIFT_ROWS)) {
        lines.push(`- \`${escapeMarkdown(s)}\``);
      }
      lines.push("");
    }
  }

  lines.push("---", "_Generated offline by `prompt2aws` · Human Approval Gate enforced for all topology/IaC changes._", "");
  return redactSecrets(lines.join("\n"));
}

function parseArgs(argv) {
  const opts = {};
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i];
    if (!key.startsWith("--")) continue;
    const val = i + 1 < argv.length && !argv[i + 1].startsWith("--") ? argv[++i] : "true";
    opts[key.slice(2)] = val;
  }
  return opts;
}

function readOptionalJson(filePath, baseDir) {
  if (!filePath) return null;
  const safePath = assertConfinedPath(filePath, baseDir);
  if (!fs.existsSync(safePath)) return null;
  return JSON.parse(fs.readFileSync(safePath, "utf8"));
}

export function main(argv = process.argv.slice(2)) {
  const opts = parseArgs(argv);
  const workspace = path.resolve(opts.workspace || process.cwd());
  const diagramPath = opts.diagram || "";
  const iacPath = opts.iac || "";
  if (diagramPath) assertConfinedPath(diagramPath, workspace);
  if (iacPath) assertConfinedPath(iacPath, workspace);

  const outPath = assertConfinedPath(opts.out || "pr-comment.md", workspace);
  const reviewBundle = readOptionalJson(opts["review-json"], workspace);
  const guardrailsReport = readOptionalJson(opts["guardrails-json"], workspace);
  const driftReport = readOptionalJson(opts["drift-json"], workspace);
  const budgetUsd = opts.budget && opts.budget !== "" ? Number(opts.budget) : null;
  const strictGuardrails = opts.strict !== "false";

  const markdown = renderPrReviewComment({
    diagramPath,
    iacPath,
    iacKind: opts["iac-kind"] || "terraform",
    budgetUsd: Number.isFinite(budgetUsd) ? budgetUsd : null,
    strictGuardrails,
    reviewBundle,
    guardrailsReport,
    driftReport,
  });

  fs.mkdirSync(path.dirname(outPath), { recursive: true });
  fs.writeFileSync(outPath, markdown, "utf8");
  return outPath;
}

if (process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href) {
  main();
}
