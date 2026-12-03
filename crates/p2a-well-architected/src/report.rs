//! Deterministic Markdown & JSON workload report exporter for Well-Architected reviews.

use crate::model::ArchitectureReviewReport;

/// Renders a deterministic Markdown report suitable for PR reviews, CLI output, and downloads.
pub fn render_review_markdown(report: &ArchitectureReviewReport) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# AWS Well-Architected & Security Guardrails Report — `{}`\n\n",
        report.document_id
    ));
    out.push_str(&format!(
        "- **Engine:** `{}` | **Ruleset:** `{}` (`{}`)\n",
        report.engine_version, report.ruleset_version, report.ruleset_hash
    ));
    out.push_str(&format!(
        "- **Document Revision:** `r{}` | **Topology Fingerprint:** `{}`\n",
        report.document_revision, report.topology_fingerprint
    ));
    out.push_str(&format!(
        "- **Guardrail Gate:** **{}** (strict: `{}`) | Open: `{}` · Unknown: `{}` · Waived: `{}` · Blocking: `{}`\n\n",
        if report.guardrail_passed { "PASS" } else { "BLOCKED" },
        report.strict_guardrails,
        report.summary.open_count,
        report.summary.unknown_count,
        report.summary.waived_count,
        report.summary.blocking_guardrails
    ));

    if report.findings.is_empty() {
        out.push_str("No open or unknown findings detected.\n");
        return out;
    }

    out.push_str("| Severity | Status | Rule ID | Pillar | Affected | Title |\n");
    out.push_str("| :--- | :--- | :--- | :--- | :--- | :--- |\n");
    for f in &report.findings {
        out.push_str(&format!(
            "| `{}` | `{}` | `{}` | {} | `{}` | {} |\n",
            f.severity.as_str(),
            f.status.as_str(),
            f.rule_id,
            f.pillar.display_name(),
            f.affected_ids.join(", "),
            f.title.replace('|', "\\|")
        ));
    }

    out.push_str("\n## Findings Detail & Remediation\n\n");
    for f in &report.findings {
        out.push_str(&format!(
            "### `[{}]` {} (`{}` / `{}`)\n",
            f.rule_id,
            f.title,
            f.severity.as_str(),
            f.status.as_str()
        ));
        out.push_str(&format!("- **Finding ID:** `{}`\n", f.finding_id));
        out.push_str(&format!("- **Rationale:** {}\n", f.rationale));
        if let Some(ref note) = f.waiver_note {
            out.push_str(&format!("- **Waiver:** {note}\n"));
        }
        if !f.evidence.is_empty() {
            out.push_str("- **Evidence:**\n");
            for ev in &f.evidence {
                out.push_str(&format!(
                    "  - `{}`.{}: observed `{}`, expected `{}`\n",
                    ev.element_id, ev.field, ev.observed, ev.expected
                ));
            }
        }
        if !f.remediation.is_empty() {
            out.push_str("- **Remediation:**\n");
            for r in &f.remediation {
                out.push_str(&format!("  - {}\n", r.step));
            }
        }
        out.push('\n');
    }
    out
}
