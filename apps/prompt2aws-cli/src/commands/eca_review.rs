//! `review` (Markdown, JSON, SARIF 2.1.0, `--autofix`) and `guardrails` CLI subcommands (`CLI-0`, `CLI-5`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clap::{Args, ValueEnum};
use p2a_application::{redact_chat_text, ArchitectureReviewBundle};
use p2a_ports::{ApprovalActor, NeverCancelled};
use p2a_schema::{fingerprint_topology, to_canonical_json, to_canonical_yaml};

use crate::commands::input::{load_document_from_path, InputTarget, InputTargetArgs};
use crate::commands::output::{confirm_or_require_yes, load_document_with_global};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReviewFormat {
    Markdown,
    Json,
    Sarif,
}

#[derive(Debug, Args)]
pub struct ReviewArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Output format (`markdown`, `json`, or `sarif` 2.1.0).
    #[arg(long, value_enum, default_value_t = ReviewFormat::Markdown)]
    pub format: ReviewFormat,
    /// Include NotApplicable rules explicitly for full audit trail.
    #[arg(long)]
    pub include_na: bool,
    /// Preview or apply a deterministic 1-click Auto-Fix for a specific finding ID.
    #[arg(long, value_name = "FINDING_ID")]
    pub autofix: Option<String>,
    /// Apply the `--autofix` patch to the source file or `--doc` workspace document (requires `--yes` or TTY confirm).
    #[arg(long)]
    pub apply: bool,
    /// Expected live document revision for CAS when `--autofix --apply --doc <ID>` is used.
    #[arg(long)]
    pub expected_revision: Option<u64>,
    /// Confirm applying `--autofix --apply` without interactive TTY prompt.
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct GuardrailsArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Enforce strict blocking on Critical and High findings.
    #[arg(long)]
    pub strict: bool,
    /// Optional monthly USD budget threshold.
    #[arg(long)]
    pub budget: Option<f64>,
    /// Emit JSON report.
    #[arg(long)]
    pub json: bool,
}

fn sarif_level(severity: &str) -> &'static str {
    match severity {
        "critical" | "high" => "error",
        "medium" => "warning",
        _ => "note",
    }
}

fn build_sarif_report(bundle: &ArchitectureReviewBundle, artifact_uri: &str) -> serde_json::Value {
    let mut rules_by_id: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let mut results = Vec::new();

    for f in &bundle.review.findings {
        let sev = f.severity.as_str();
        let status = f.status.as_str();
        let pillar = f.pillar.as_str();
        let level = sarif_level(sev);
        let title_clean = redact_chat_text(&f.title);
        let rationale_clean = redact_chat_text(&f.rationale);

        rules_by_id.entry(f.rule_id.clone()).or_insert_with(|| {
            serde_json::json!({
                "id": f.rule_id,
                "name": title_clean,
                "shortDescription": { "text": title_clean },
                "fullDescription": { "text": rationale_clean },
                "defaultConfiguration": { "level": level },
                "properties": {
                    "pillar": pillar,
                    "severity": sev,
                    "rule_version": f.rule_version,
                }
            })
        });

        let kind = match status {
            "open" => "fail",
            "resolved" => "pass",
            "not_applicable" => "notApplicable",
            _ => "review",
        };
        let logical_locs: Vec<serde_json::Value> = if f.affected_ids.is_empty() {
            vec![serde_json::json!({
                "fullyQualifiedName": bundle.review.document_id,
                "kind": "architecture-document",
            })]
        } else {
            f.affected_ids
                .iter()
                .map(|id| {
                    serde_json::json!({
                        "fullyQualifiedName": id,
                        "kind": "aws-resource",
                    })
                })
                .collect()
        };

        results.push(serde_json::json!({
            "ruleId": f.rule_id,
            "level": level,
            "kind": kind,
            "message": {
                "text": format!("[{}] {}: {}", f.finding_id, title_clean, rationale_clean),
            },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": artifact_uri }
                },
                "logicalLocations": logical_locs,
            }],
            "properties": {
                "finding_id": f.finding_id,
                "status": status,
                "pillar": pillar,
                "severity": sev,
                "autofix_available": f.autofix_available,
            }
        }));
    }

    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "prompt2aws",
                    "version": env!("CARGO_PKG_VERSION"),
                    "informationUri": "https://github.com/prompt2aws/prompt2aws",
                    "rules": rules_by_id.into_values().collect::<Vec<_>>(),
                }
            },
            "results": results,
            "properties": {
                "document_id": bundle.review.document_id,
                "document_revision": bundle.review.document_revision,
                "ruleset_hash": bundle.review.ruleset_hash,
                "guardrail_passed": bundle.review.guardrail_passed,
            }
        }]
    })
}

fn sanitize_artifact_uri(target: &InputTarget<'_>) -> String {
    match target {
        InputTarget::File(path) => path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("architecture.p2a.yaml")
            .to_string(),
        InputTarget::Stdin => "stdin://document".to_string(),
        InputTarget::Doc(id) => format!("doc://{id}"),
    }
}

fn is_json_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

fn run_autofix_flow(
    args: &ReviewArgs,
    finding_id: &str,
    input_target: InputTarget<'_>,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    if args.apply && matches!(input_target, InputTarget::Stdin) {
        return Err(CliFailure::runtime(
            "cannot apply --autofix in-place to stdin '-'; pass a file path or --doc <ID>",
        ));
    }
    let file_target: Option<PathBuf> = match input_target {
        InputTarget::File(p) => Some(p.to_path_buf()),
        _ => None,
    };
    let doc_id_target: Option<String> = match input_target {
        InputTarget::Doc(id) => Some(id.to_string()),
        _ => None,
    };

    let doc = load_document_with_global(input_target, global)?;
    let now = unix_now_secs();
    let preview_rt = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let snap = preview_rt.services.catalog.snapshot();
    let preview = preview_rt
        .services
        .governance
        .preview_finding_autofix(&doc, &snap, finding_id, args.budget, now, &NeverCancelled)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if !args.apply {
        let out = serde_json::to_string_pretty(&serde_json::json!({
            "committed": false,
            "auto_fix": preview.auto_fix,
            "edit_gate_fingerprint": preview.edit_gate_fingerprint,
            "cost_delta": preview.guardrail_preview.cost_delta,
            "proposed_review_passed": preview.guardrail_preview.proposed_review.guardrail_passed,
            "proposed_document": preview.proposed_document,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
        return Ok(());
    }

    if let Some(path) = file_target.as_deref() {
        let approved = preview_rt.prepare_output_file(
            path,
            args.yes,
            false,
            "apply Well-Architected autofix in place",
        )?;
        let current_disk_doc = load_document_from_path(&approved)?;
        let current_fp = fingerprint_topology(&current_disk_doc)
            .map_err(|err| CliFailure::validation(err.to_string()))?;
        if current_fp != preview.edit_gate_fingerprint {
            return Err(CliFailure::conflict(
                "EDIT_GATE_CONFLICT: file changed on disk during autofix preview; aborting",
            ));
        }
        let serialized = if is_json_path(&approved) {
            to_canonical_json(&preview.proposed_document)
        } else {
            to_canonical_yaml(&preview.proposed_document)
        }
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        preview_rt.write_file_atomic(&approved, serialized.as_bytes())?;
        let out = serde_json::to_string_pretty(&serde_json::json!({
            "committed": true,
            "target": "file",
            "finding_id": finding_id,
            "path": approved,
            "auto_fix": preview.auto_fix,
        }))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
        return Ok(());
    }

    let doc_id = doc_id_target.ok_or_else(|| {
        CliFailure::runtime("missing --doc <ID> or file target for --autofix --apply")
    })?;
    confirm_or_require_yes(
        args.yes,
        &format!("Apply Well-Architected autofix '{finding_id}' to document '{doc_id}'?"),
    )?;
    let write_rt = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let _lock = write_rt.acquire_write_lock("cli-user", now, 60)?;
    let live_doc = write_rt
        .services
        .workspace()
        .open_document(&doc_id)
        .map_err(|err| CliFailure::from_application_error(&err))?
        .ok_or_else(|| CliFailure::runtime(format!("document '{doc_id}' not found")))?;
    let expected_rev = args.expected_revision.unwrap_or(live_doc.document_revision);
    if live_doc.document_revision != expected_rev {
        return Err(CliFailure::conflict(format!(
            "EDIT_GATE_CONFLICT: expected revision {expected_rev}, live revision is {}",
            live_doc.document_revision
        )));
    }
    let live_fp =
        fingerprint_topology(&live_doc).map_err(|err| CliFailure::validation(err.to_string()))?;
    if live_fp != preview.edit_gate_fingerprint {
        return Err(CliFailure::conflict(
            "EDIT_GATE_CONFLICT: workspace document topology changed since autofix preview",
        ));
    }

    let mut next_doc = preview.proposed_document;
    next_doc.meta.id = doc_id.clone();
    let (summary, version, _) = write_rt
        .services
        .import_or_replace_document(
            next_doc,
            Some(expected_rev),
            &ApprovalActor::CliUser,
            &format!("Applied Well-Architected autofix for {finding_id}"),
            now,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let out = serde_json::to_string_pretty(&serde_json::json!({
        "committed": true,
        "target": "workspace_doc",
        "finding_id": finding_id,
        "document_id": summary.id,
        "document_revision": summary.document_revision,
        "version_id": version.version_id,
    }))
    .map_err(|err| CliFailure::runtime(err.to_string()))?;
    println!("{out}");
    Ok(())
}

pub fn run_review(args: ReviewArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    if let Some(finding_id) = args.autofix.as_deref() {
        return run_autofix_flow(&args, finding_id, input_target, global);
    }
    if args.apply {
        return Err(CliFailure::runtime(
            "--apply requires --autofix <FINDING_ID>",
        ));
    }

    let artifact_uri = sanitize_artifact_uri(&input_target);
    let doc = load_document_with_global(input_target, global)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let bundle = runtime
        .services
        .governance
        .review_document(
            &doc,
            args.budget,
            Vec::new(),
            unix_now_secs(),
            false,
            args.include_na,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    match args.format {
        ReviewFormat::Markdown => print!("{}", bundle.markdown_report),
        ReviewFormat::Json => {
            let out = serde_json::to_string_pretty(&bundle)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{out}");
        }
        ReviewFormat::Sarif => {
            let sarif = build_sarif_report(&bundle, &artifact_uri);
            let out = serde_json::to_string_pretty(&sarif)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{out}");
        }
    }
    Ok(())
}

pub fn run_guardrails(args: GuardrailsArgs, global: &GlobalCliArgs) -> Result<(), CliFailure> {
    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::compute_only(global))?;
    let bundle = runtime
        .services
        .governance
        .review_document(
            &doc,
            args.budget,
            Vec::new(),
            unix_now_secs(),
            args.strict,
            false,
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        let out = serde_json::to_string_pretty(&bundle.review)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{out}");
    } else {
        println!(
            "Guardrails ({}): {} | open={} unknown={} blocking={} | est=${:.2}/mo",
            if args.strict { "strict" } else { "standard" },
            if bundle.review.guardrail_passed {
                "PASS"
            } else {
                "BLOCKED"
            },
            bundle.review.summary.open_count,
            bundle.review.summary.unknown_count,
            bundle.review.summary.blocking_guardrails,
            bundle.pricing.total_monthly_usd_est
        );
        for f in &bundle.review.findings {
            println!(
                "  [{}] ({}/{}) {} -> {:?}",
                f.rule_id,
                f.severity.as_str(),
                f.status.as_str(),
                f.title,
                f.affected_ids
            );
        }
    }

    if !bundle.review.guardrail_passed {
        return Err(CliFailure::validation(
            "architecture guardrails check blocked due to open findings",
        ));
    }
    Ok(())
}
