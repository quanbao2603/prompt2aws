//! Bounded monorepo `--dir` evaluation and `--fail-on` severity thresholds (`C2-3`).

use std::path::Path;

use clap::ValueEnum;
use p2a_application::{redact_chat_text, ArchitectureReviewBundle, GovernanceFailOn, PolicyWaiver};
use p2a_schema::ArchitectureDocument;

use crate::commands::eca_pr_comment::render_pr_comment;
use crate::commands::eca_review::{ReviewArgs, ReviewFormat};
use crate::commands::eca_sarif::{build_batch_sarif_report, BatchSarifItem};
use crate::commands::input::{parse_document_bytes, scan_p2a_raw_directory, MAX_DOC_INPUT_BYTES};
use crate::commands::policy_eval::ResolvedGovernancePolicy;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::CliRuntime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum FailOnThreshold {
    #[default]
    None,
    Critical,
    High,
    Medium,
    Low,
}

impl FailOnThreshold {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    pub const fn to_governance(self) -> GovernanceFailOn {
        match self {
            Self::None => GovernanceFailOn::None,
            Self::Critical => GovernanceFailOn::Critical,
            Self::High => GovernanceFailOn::High,
            Self::Medium => GovernanceFailOn::Medium,
            Self::Low => GovernanceFailOn::Low,
        }
    }

    pub const fn from_governance(value: GovernanceFailOn) -> Self {
        match value {
            GovernanceFailOn::None => Self::None,
            GovernanceFailOn::Critical => Self::Critical,
            GovernanceFailOn::High => Self::High,
            GovernanceFailOn::Medium => Self::Medium,
            GovernanceFailOn::Low => Self::Low,
        }
    }
}

pub fn finding_meets_threshold(status: &str, severity: &str, threshold: FailOnThreshold) -> bool {
    if status != "open" {
        return false;
    }
    match threshold {
        FailOnThreshold::None => false,
        FailOnThreshold::Critical => severity == "critical",
        FailOnThreshold::High => matches!(severity, "critical" | "high"),
        FailOnThreshold::Medium => matches!(severity, "critical" | "high" | "medium"),
        FailOnThreshold::Low => matches!(severity, "critical" | "high" | "medium" | "low"),
    }
}

pub fn bundle_fails_threshold(
    bundle: &ArchitectureReviewBundle,
    threshold: FailOnThreshold,
) -> bool {
    bundle
        .review
        .findings
        .iter()
        .any(|f| finding_meets_threshold(f.status.as_str(), f.severity.as_str(), threshold))
}

#[derive(Debug)]
pub struct BatchDocEntry {
    pub rel_uri: String,
    pub outcome: Result<ArchitectureDocument, String>,
}

pub fn scan_p2a_directory_bounded(dir: &Path) -> Result<Vec<BatchDocEntry>, CliFailure> {
    let raw_files = scan_p2a_raw_directory(dir, MAX_DOC_INPUT_BYTES)?;
    Ok(raw_files
        .into_iter()
        .map(|raw| {
            let outcome = raw.bytes.and_then(|bytes| {
                parse_document_bytes(&bytes, Some(&raw.abs_path))
                    .map_err(|e| redact_chat_text(&e.message))
            });
            BatchDocEntry {
                rel_uri: raw.rel_uri,
                outcome: outcome.map_err(|e| redact_chat_text(&e)),
            }
        })
        .collect())
}

#[derive(Debug)]
pub struct BatchEvaluationSummary {
    pub items: Vec<(String, Result<ArchitectureReviewBundle, String>)>,
    pub read_errors: usize,
    pub expired_total: usize,
}

pub fn evaluate_batch_reviews(
    runtime: &CliRuntime,
    dir: &Path,
    budget: Option<f64>,
    waivers: &[PolicyWaiver],
    strict_engine: bool,
    include_na: bool,
) -> Result<BatchEvaluationSummary, CliFailure> {
    let entries = scan_p2a_directory_bounded(dir)?;
    let now = unix_now_secs();
    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let res = match entry.outcome {
            Ok(doc) => runtime
                .services
                .governance
                .review_document(
                    &doc,
                    budget,
                    waivers.to_vec(),
                    now,
                    strict_engine,
                    include_na,
                )
                .map_err(|err| redact_chat_text(&err.to_string())),
            Err(err) => Err(err),
        };
        items.push((entry.rel_uri, res));
    }
    let read_errors = items.iter().filter(|(_, r)| r.is_err()).count();
    let expired_total = items
        .iter()
        .filter_map(|(_, r)| r.as_ref().ok())
        .map(|b| b.review.summary.expired_waivers_count)
        .sum();
    Ok(BatchEvaluationSummary {
        items,
        read_errors,
        expired_total,
    })
}

pub(super) fn run_review_dir(
    runtime: &CliRuntime,
    dir: &Path,
    args: &ReviewArgs,
    policy: &ResolvedGovernancePolicy,
    approved_out: Option<&Path>,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let batch = evaluate_batch_reviews(
        runtime,
        dir,
        args.budget,
        &policy.waivers,
        false,
        args.include_na,
    )?;
    let evaluated = batch.items;
    let read_errors = batch.read_errors;
    let expired_total = batch.expired_total;
    let threshold_failed = evaluated
        .iter()
        .filter_map(|(_, r)| r.as_ref().ok())
        .any(|b| bundle_fails_threshold(b, policy.fail_on));
    let expired_failed = policy.fail_on_expired_waivers && expired_total > 0;
    let passed = read_errors == 0 && !threshold_failed && !expired_failed;
    let item_refs: Vec<(&str, Result<&ArchitectureReviewBundle, &str>)> = evaluated
        .iter()
        .map(|(u, r)| (u.as_str(), r.as_ref().map_err(String::as_str)))
        .collect();

    let rendered = match args.format {
        ReviewFormat::Sarif => {
            let sarif_items: Vec<BatchSarifItem<'_>> = item_refs
                .iter()
                .map(|&(artifact_uri, outcome)| BatchSarifItem {
                    artifact_uri,
                    outcome,
                })
                .collect();
            serde_json::to_string_pretty(&build_batch_sarif_report(&sarif_items))
                .map_err(|e| CliFailure::runtime(e.to_string()))?
        }
        ReviewFormat::Json => {
            let total_usd: f64 = evaluated
                .iter()
                .filter_map(|(_, r)| r.as_ref().ok())
                .map(|b| b.pricing.total_monthly_usd_est)
                .sum();
            let files_json: Vec<_> = item_refs
                .iter()
                .map(|&(path, res)| match res {
                    Ok(bundle) => serde_json::json!({ "path": path, "ok": true, "bundle": bundle }),
                    Err(err) => serde_json::json!({ "path": path, "ok": false, "error": err }),
                })
                .collect();
            serde_json::to_string_pretty(&serde_json::json!({
                "mode": "batch_dir",
                "files_scanned": evaluated.len(),
                "files_succeeded": evaluated.len().saturating_sub(read_errors),
                "files_failed": read_errors,
                "total_est_monthly_usd": total_usd,
                "expired_waivers_count": expired_total,
                "passed": passed,
                "files": files_json,
            }))
            .map_err(|e| CliFailure::runtime(e.to_string()))?
        }
        ReviewFormat::PrComment => {
            render_pr_comment(&item_refs, &dir.to_string_lossy(), args.budget, passed)
        }
        ReviewFormat::Markdown => item_refs
            .iter()
            .map(|&(p, r)| match r {
                Ok(b) => format!("<!-- file: {p} -->\n{}", b.markdown_report),
                Err(e) => format!("<!-- file: {p} -->\nERROR reading `{p}`: {e}\n\n"),
            })
            .collect::<Vec<_>>()
            .join(""),
    };

    if let Some(target) = approved_out {
        runtime.write_file_atomic(target, rendered.as_bytes())?;
    } else if matches!(
        args.format,
        ReviewFormat::Markdown | ReviewFormat::PrComment
    ) {
        print!("{rendered}");
    } else {
        println!("{rendered}");
    }
    if expired_total > 0 && !global.suppress_stderr_text() {
        eprintln!("WARNING: {expired_total} policy waiver(s) have expired and reverted to open");
    }
    if read_errors > 0 {
        return Err(CliFailure::validation(format!(
            "batch review encountered {read_errors} unreadable or invalid document(s)"
        )));
    }
    if expired_failed {
        return Err(CliFailure::validation(format!(
            "{expired_total} policy waiver(s) have expired"
        )));
    }
    if threshold_failed {
        return Err(CliFailure::validation(format!(
            "review failed threshold --fail-on {}",
            policy.fail_on.as_str()
        )));
    }
    Ok(())
}
