//! Formatting and rendering helpers for `review` CLI artifacts (Markdown, JSON, SARIF, PR comment).

use p2a_application::{ArchitectureReviewBundle, GovernanceReportService};

use super::policy_budget::attach_budget_evaluation_json;
use super::types::ReviewFormat;
use crate::commands::input::InputTarget;
use crate::commands::CliFailure;

pub(crate) fn sanitize_artifact_uri(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(path) => {
            let rel_or_raw = if path.is_relative() {
                path.to_string_lossy().into_owned()
            } else if let Ok(cwd) = std::env::current_dir() {
                let canon_cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
                let canon_path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                canon_path
                    .strip_prefix(&canon_cwd)
                    .map(|rel| rel.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let fallback = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("architecture.p2a.yaml");
            GovernanceReportService::sanitize_artifact_uri(&rel_or_raw, fallback)
        }
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => GovernanceReportService::doc_artifact_uri(id),
    }
}

pub(crate) fn single_target_label(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(p) => p.to_string_lossy().replace('\\', "/"),
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => format!("doc://{id}"),
    }
}

pub(crate) fn render_review_output(
    format: ReviewFormat,
    bundle: &ArchitectureReviewBundle,
    live_payload: Option<&serde_json::Value>,
    artifact_uri: &str,
    target_label: &str,
    reports: &GovernanceReportService,
    passed: bool,
) -> Result<String, CliFailure> {
    match format {
        ReviewFormat::Markdown => Ok(bundle.markdown_report.clone()),
        ReviewFormat::Json => {
            let val = if let Some(live) = live_payload {
                serde_json::json!({ "bundle": bundle, "live_governance": live })
            } else {
                serde_json::to_value(bundle).map_err(|err| CliFailure::runtime(err.to_string()))?
            };
            attach_budget_evaluation_json(val, &bundle.budget_evaluation)
        }
        ReviewFormat::Sarif => {
            let sarif = reports.build_bundle_sarif(
                bundle,
                artifact_uri,
                bundle.budget_evaluation.effective_monthly_budget_usd,
                bundle.budget_evaluation.monthly_budget_enforced,
            );
            serde_json::to_string_pretty(&sarif).map_err(|err| CliFailure::runtime(err.to_string()))
        }
        ReviewFormat::PrComment => Ok(reports.render_single_bundle_pr_comment(
            bundle,
            target_label,
            bundle.budget_evaluation.effective_monthly_budget_usd,
            passed,
        )),
    }
}
