//! Well-Architected review, BOM, and checklist sections of the offline Architecture Specification.

use std::fmt::Write as _;

use p2a_catalog::CatalogRegistry;
use p2a_schema::ArchitectureDocument;
use p2a_well_architected::{
    review_architecture_with_catalog, FindingStatus, PolicyWaiver, ReviewOptions,
};

use super::GenerateSpecRequest;
use crate::pricing_service::PricingReport;

pub(super) fn write_review_section(
    md: &mut String,
    doc: &ArchitectureDocument,
    catalog: &CatalogRegistry,
    req: &GenerateSpecRequest,
    pricing_opt: Option<&PricingReport>,
) -> usize {
    let mut open_findings_count = 0usize;
    let _ = writeln!(md, "## 4. Well-Architected & Security Review\n");
    let est_usd = pricing_opt.map(|p| p.total_monthly_usd_est);
    let review_opts = ReviewOptions {
        now_epoch_secs: req.now_epoch_secs,
        monthly_budget_usd: None,
        estimated_monthly_usd: est_usd,
        unpriced_node_ids: Vec::new(),
        waivers: Vec::<PolicyWaiver>::new(),
        include_not_applicable: false,
        strict_guardrails: false,
    };
    if let Ok(review) = review_architecture_with_catalog(doc, &review_opts, catalog) {
        open_findings_count = review.summary.open_count;
        let _ = writeln!(
            md,
            "- **Ruleset:** `{}` (`{}`)",
            review.ruleset_version,
            review.ruleset_hash.chars().take(16).collect::<String>()
        );
        let _ = writeln!(
            md,
            "- **Guardrail Status:** {}",
            if review.guardrail_passed {
                "PASS"
            } else {
                "NEEDS ATTENTION"
            }
        );
        let _ = writeln!(
            md,
            "- **Summary:** {} open · {} needs config · {} waived · {} blocking guardrails\n",
            review.summary.open_count,
            review.summary.unknown_count,
            review.summary.waived_count,
            review.summary.blocking_guardrails
        );
        let open_findings: Vec<_> = review
            .findings
            .iter()
            .filter(|f| f.status == FindingStatus::Open)
            .take(12)
            .collect();
        if !open_findings.is_empty() {
            md.push_str("| Severity | Pillar | Rule | Finding | Remediation |\n");
            md.push_str("|---|---|---|---|---|\n");
            for f in open_findings {
                let sev = format!("{:?}", f.severity).to_ascii_uppercase();
                let pillar = format!("{:?}", f.pillar).to_ascii_lowercase();
                let rem = f
                    .remediation
                    .first()
                    .map(|r| r.step.replace('|', "\\|"))
                    .unwrap_or_else(|| "Review recommendation".to_string());
                let _ = writeln!(
                    md,
                    "| {} | {} | `{}` | {} | {} |",
                    sev,
                    pillar,
                    f.rule_id,
                    f.title.replace('|', "\\|"),
                    rem
                );
            }
            md.push('\n');
        } else {
            md.push_str("_No open Well-Architected or guardrail violations detected._\n\n");
        }
    }
    open_findings_count
}

pub(super) fn write_bom_section(
    md: &mut String,
    pricing_opt: Option<PricingReport>,
) -> Option<f64> {
    let mut estimated_monthly_usd: Option<f64> = None;
    let _ = writeln!(md, "## 5. Monthly AWS Cost Breakdown (BOM)\n");
    if let Some(pricing) = pricing_opt {
        estimated_monthly_usd = Some(pricing.total_monthly_usd_est);
        let _ = writeln!(
            md,
            "- **Currency:** {} · **Region:** `{}` · **Price Source:** `{}` · **Confidence:** `{}`",
            pricing.currency, pricing.region, pricing.price_source, pricing.confidence
        );
        let _ = writeln!(
            md,
            "- **Monthly Estimate Range:** `${:.2}` (Min) — **`${:.2}`** (Estimated) — `${:.2}` (Max)\n",
            pricing.total_monthly_usd_min,
            pricing.total_monthly_usd_est,
            pricing.total_monthly_usd_max
        );
        if !pricing.line_items.is_empty() {
            md.push_str("| Node | Service | SKU | Qty | Est / Month | Assumption |\n");
            md.push_str("|---|---|---|---|---|---|\n");
            for item in &pricing.line_items {
                let _ = writeln!(
                    md,
                    "| {} | `{}` | {} | {} | `${:.2}` | {} |",
                    item.label.replace('|', "\\|"),
                    item.service_key,
                    item.sku.as_deref().unwrap_or("default"),
                    item.quantity.unwrap_or(1.0),
                    item.monthly_usd_est,
                    item.assumption.replace('|', "\\|")
                );
            }
            md.push('\n');
        }
    } else {
        md.push_str("_Pricing estimate unavailable._\n\n");
    }
    estimated_monthly_usd
}

pub(super) fn write_checklist_section(md: &mut String) {
    let _ = writeln!(md, "## 6. Operational & Deployment Checklist\n");
    md.push_str("- [ ] Validate architecture topology & AWS scope with `p2a-validator`\n");
    md.push_str("- [ ] Review Security & Well-Architected findings and apply or waive items\n");
    md.push_str(
        "- [ ] Verify Terraform HCL / CloudFormation / CDK output and run `terraform plan`\n",
    );
    md.push_str("- [ ] Test traffic behavior and bottlenecks in Simulation\n");
    md.push_str("- [ ] Sync local diagrams with workspace IaC via Drift Detection\n");
}
