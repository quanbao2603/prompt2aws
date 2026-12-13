//! Compact `< 4 KiB` GitHub PR summary Markdown renderer (`C2-3`).

use p2a_application::{redact_chat_text, ArchitectureReviewBundle};

pub const PR_COMMENT_MARKER: &str = "<!-- prompt2aws-review-summary -->";
const MAX_PR_COMMENT_BYTES: usize = 4096;

const PILLARS: [(&str, &str); 6] = [
    ("operational_excellence", "Operational Excellence"),
    ("security", "Security"),
    ("reliability", "Reliability"),
    ("performance_efficiency", "Performance Efficiency"),
    ("cost_optimization", "Cost Optimization"),
    ("sustainability", "Sustainability"),
];

fn sanitize_md_cell(raw: &str, max_chars: usize) -> String {
    let cleaned = redact_chat_text(raw)
        .replace(['\r', '\n'], " ")
        .replace('|', "\\|");
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut s: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
        s.push_str("...");
        s
    }
}

fn severity_rank(sev: &str) -> u8 {
    match sev {
        "critical" => 0,
        "high" => 1,
        "medium" => 2,
        "low" => 3,
        _ => 4,
    }
}

/// Renders a deterministic, redacted `< 4 KiB` PR review summary with the 6-pillar table.
pub fn render_pr_comment(
    entries: &[(&str, Result<&ArchitectureReviewBundle, &str>)],
    target_label: &str,
    budget_usd: Option<f64>,
    passed: bool,
) -> String {
    let mut total_est_usd = 0.0_f64;
    let mut open_total = 0usize;
    let mut waived_total = 0usize;
    let mut expired_total = 0usize;
    let mut read_errors = 0usize;
    let mut blocking_rows: Vec<(u8, String)> = Vec::new();

    for (uri, res) in entries {
        match res {
            Ok(bundle) => {
                total_est_usd += bundle.pricing.total_monthly_usd_est;
                open_total += bundle.review.summary.open_count;
                waived_total += bundle.review.summary.waived_count;
                expired_total += bundle.review.summary.expired_waivers_count;
                for f in &bundle.review.findings {
                    if f.status.as_str() == "open" {
                        blocking_rows.push((
                            severity_rank(f.severity.as_str()),
                            format!(
                                "| `{}` | `{}` | `{}` | {} |\n",
                                sanitize_md_cell(uri, 40),
                                sanitize_md_cell(&f.rule_id, 28),
                                f.severity.as_str(),
                                sanitize_md_cell(&f.title, 56),
                            ),
                        ));
                    }
                }
            }
            Err(err) => {
                read_errors += 1;
                blocking_rows.push((
                    0,
                    format!(
                        "| `{}` | `READ-ERROR` | `high` | {} |\n",
                        sanitize_md_cell(uri, 40),
                        sanitize_md_cell(err, 56),
                    ),
                ));
            }
        }
    }
    blocking_rows.sort_by_key(|(rank, _)| *rank);

    let status = if passed { "PASS" } else { "BLOCKED" };
    let budget_note = budget_usd
        .map(|b| format!(" (budget: `${b:.2}/mo`)"))
        .unwrap_or_default();

    let mut out = String::new();
    out.push_str(PR_COMMENT_MARKER);
    out.push('\n');
    out.push_str("## prompt2aws Architecture Review\n\n");
    out.push_str(&format!(
        "- **Target:** `{}` | **Files:** `{}` (errors: `{}`)\n",
        sanitize_md_cell(target_label, 80),
        entries.len(),
        read_errors
    ));
    out.push_str(&format!(
        "- **Status:** **{status}** | **est_monthly_usd:** `${total_est_usd:.2}/mo`{budget_note}\n"
    ));
    out.push_str(&format!(
        "- **Findings:** open=`{open_total}` · waived=`{waived_total}` · expired_waivers=`{expired_total}`\n\n"
    ));
    out.push_str("| Pillar | Open | Crit/High | Waived | Status |\n");
    out.push_str("| :--- | :---: | :---: | :---: | :--- |\n");

    for (pillar_key, pillar_name) in PILLARS {
        let (mut p_open, mut p_ch, mut p_waived) = (0usize, 0usize, 0usize);
        for (_, res) in entries {
            if let Ok(bundle) = res {
                for f in &bundle.review.findings {
                    if f.pillar.as_str() == pillar_key {
                        match f.status.as_str() {
                            "open" => {
                                p_open += 1;
                                if matches!(f.severity.as_str(), "critical" | "high") {
                                    p_ch += 1;
                                }
                            }
                            "waived" => p_waived += 1,
                            _ => {}
                        }
                    }
                }
            }
        }
        let p_status = if p_ch > 0 {
            "BLOCKED"
        } else if p_open > 0 {
            "WARN"
        } else {
            "PASS"
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            pillar_name, p_open, p_ch, p_waived, p_status
        ));
    }

    if blocking_rows.is_empty() {
        out.push_str("\nNo open findings.\n");
    } else {
        out.push_str("\n### Top Blocking Findings\n\n");
        out.push_str("| File | Rule | Severity | Title |\n| :--- | :--- | :--- | :--- |\n");
        let mut included = 0usize;
        for (_, row) in &blocking_rows {
            if included >= 8 || out.len() + row.len() + 72 >= MAX_PR_COMMENT_BYTES {
                break;
            }
            out.push_str(row);
            included += 1;
        }
        let omitted = blocking_rows.len().saturating_sub(included);
        if omitted > 0 && out.len() + 64 < MAX_PR_COMMENT_BYTES {
            out.push_str(&format!("\n_Omitted {omitted} additional finding(s)._\n"));
        }
    }

    if out.len() >= MAX_PR_COMMENT_BYTES {
        let mut cut = MAX_PR_COMMENT_BYTES - 1;
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    out
}
