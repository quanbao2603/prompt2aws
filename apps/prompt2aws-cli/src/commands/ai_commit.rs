//! CLI AI proposal approval, Edit Gate verification, and commit/audit helpers.

use std::io::{self, IsTerminal as _, Write as _};
use std::path::Path;

use p2a_ai::SemanticHealStatus;
use p2a_application::{
    AiProposalPreview, AppServices, CommitApprovedProposalInput, CommitProposalRequest,
    CommitProposalResult, ProposalAuditEvent, ProposalProvenance,
};
use p2a_ports::{ApprovalActor, AtomicCancelFlag, ProposedAction};
use p2a_schema::{fingerprint_topology, to_canonical_yaml, ArchitectureDocument};

use crate::commands::ai_long_spec::attach_long_spec_report_fields;
use crate::commands::format_utils::serialize_canonical_for_path;
use crate::commands::input::is_stdin_consumed;
use crate::commands::output::{
    build_ai_starter_document, load_document, print_proposal_diagnostics,
};
use crate::commands::progress::ensure_not_cancelled_before_commit;
use crate::commands::CliFailure;
use crate::composition::{CliReadAccess as _, WritableCliRuntime};

pub(super) struct AiPreviewCommitContext<'a> {
    pub runtime: &'a WritableCliRuntime,
    pub existing_doc: Option<&'a ArchitectureDocument>,
    pub edit_source_path: Option<&'a Path>,
    pub target_doc_id: Option<&'a str>,
    pub save_doc_id: Option<&'a str>,
    pub preview: &'a AiProposalPreview,
    pub source_digest: Option<&'a str>,
    pub out_path: Option<&'a Path>,
    pub yes: bool,
    pub json_report: bool,
    pub now_epoch_secs: u64,
    pub cancel: Option<&'a AtomicCancelFlag>,
    pub hit_deadline: bool,
}

fn redacted_provenance_json(prov: &ProposalProvenance) -> serde_json::Value {
    serde_json::json!({
        "proposal_id": prov.proposal_id,
        "document_id": prov.document_id,
        "page_id": prov.page_id,
        "base_document_revision": prov.base_document_revision,
        "base_topology_fingerprint": prov.base_topology_fingerprint,
        "base_full_fingerprint": prov.base_full_fingerprint,
        "provider_id": prov.provider_id,
        "model_id": prov.model_id,
        "request_id": prov.request_id,
        "capabilities": prov.capabilities,
        "created_at_epoch_secs": prov.created_at_epoch_secs,
        "expires_at_epoch_secs": prov.expires_at_epoch_secs,
        "prompt_redactions": prov.prompt_redactions,
    })
}

fn redacted_audit_event_json(evt: &ProposalAuditEvent) -> serde_json::Value {
    serde_json::json!({
        "proposal_id": evt.proposal_id,
        "action": evt.action,
        "actor": evt.actor,
        "document_id": evt.document_id,
        "from_revision": evt.from_revision,
        "to_revision": evt.to_revision,
        "topology_fingerprint": evt.topology_fingerprint,
        "provider_id": evt.provider_id,
        "model_id": evt.model_id,
    })
}

fn evaluate_policy_and_confirm(
    services: &AppServices,
    preview: &AiProposalPreview,
    yes: bool,
) -> Result<(), CliFailure> {
    let proposed_action = ProposedAction::CommitAiProposal {
        has_destructive_deletes: preview
            .diff
            .as_ref()
            .is_some_and(|d| d.has_destructive_deletes),
        affected_elements: preview.diff.as_ref().map_or(0, |d| d.affected_elements),
        summary: preview
            .diff
            .as_ref()
            .map(|d| d.patch_summary.clone())
            .unwrap_or_else(|| "Commit CLI AI proposal".to_string()),
    };
    let decision = services
        .workspace_policy()
        .evaluate_approval(&ApprovalActor::CliUser, &proposed_action);
    if decision.is_denied() {
        return Err(CliFailure::approval_required(
            "approval policy denied committing this AI proposal",
        ));
    }

    let approved = if !decision.requires_approval() || yes {
        true
    } else {
        if is_stdin_consumed() {
            return Err(CliFailure::approval_required(
                "stdin was already consumed; pass --yes to approve committing this proposal",
            ));
        }
        eprint!("Apply this AI proposal? [y/N]: ");
        let _ = io::stderr().flush();
        let mut answer = String::new();
        let bytes_read = io::stdin()
            .read_line(&mut answer)
            .map_err(|err| CliFailure::runtime(format!("failed reading confirmation: {err}")))?;
        if bytes_read == 0 && !io::stdin().is_terminal() {
            return Err(CliFailure::approval_required(
                "AI proposal commit requires explicit --yes in non-interactive mode",
            ));
        }
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };
    if !approved {
        return Err(CliFailure::approval_required(
            "proposal cancelled by user; nothing committed",
        ));
    }
    Ok(())
}

fn resolve_edit_gate_base_doc(
    services: &AppServices,
    ctx: &AiPreviewCommitContext<'_>,
) -> Result<ArchitectureDocument, CliFailure> {
    if let Some(doc_id) = ctx.target_doc_id {
        let Some(pre_doc) = ctx.existing_doc else {
            return Err(CliFailure::runtime(
                "missing baseline document for --doc edit",
            ));
        };
        let live_doc = services
            .document_queries()
            .get_document(doc_id)
            .map_err(|err| CliFailure::from_application_error(&err))?
            .ok_or_else(|| CliFailure::runtime(format!("document '{doc_id}' not found")))?;
        let live_fp = fingerprint_topology(&live_doc).map_err(|err| {
            CliFailure::runtime(format!(
                "failed computing live DB topology fingerprint: {err}"
            ))
        })?;
        if live_doc.document_revision != pre_doc.document_revision
            || live_fp != ctx.preview.provenance.base_topology_fingerprint
        {
            return Err(CliFailure::conflict(format!(
                "Edit Gate Conflict: document '{doc_id}' was modified in workspace while AI proposal was in progress"
            )));
        }
        return Ok(live_doc);
    }

    match (ctx.edit_source_path, ctx.existing_doc) {
        (Some(source_path), Some(pre_doc)) => {
            let live_disk_doc = load_document(source_path)?;
            let live_disk_fp = fingerprint_topology(&live_disk_doc).map_err(|err| {
                CliFailure::runtime(format!(
                    "failed computing live disk topology fingerprint: {err}"
                ))
            })?;
            if live_disk_doc.document_revision != pre_doc.document_revision
                || live_disk_fp != ctx.preview.provenance.base_topology_fingerprint
            {
                return Err(CliFailure::conflict(format!(
                    "Edit Gate Conflict: '{}' was modified on disk while AI proposal was in progress",
                    source_path.display()
                )));
            }
            Ok(live_disk_doc)
        }
        (None, Some(doc)) => Ok(doc.clone()),
        (_, None) => Ok(build_ai_starter_document(
            ctx.save_doc_id
                .unwrap_or(&ctx.preview.provenance.document_id),
            &ctx.preview.provenance.page_id,
        )),
    }
}

fn record_cli_commit_audit(
    services: &AppServices,
    committed: &CommitProposalResult,
    ctx: &AiPreviewCommitContext<'_>,
) -> Result<(), CliFailure> {
    services
        .workspace_policy()
        .record_audit_event(
            Some(&committed.document.meta.id),
            &ApprovalActor::CliUser,
            &committed.audit_event.action,
            "succeeded",
            serde_json::json!({
                "proposal_id": committed.audit_event.proposal_id,
                "from_revision": committed.audit_event.from_revision,
                "to_revision": committed.audit_event.to_revision,
                "topology_fingerprint": committed.audit_event.topology_fingerprint,
                "provider_id": committed.audit_event.provider_id,
                "model_id": committed.audit_event.model_id,
                "explicit_cli_yes": ctx.yes,
                "output_path": ctx.out_path.map(|p| p.display().to_string()),
            }),
            ctx.now_epoch_secs,
        )
        .map_err(|err| {
            CliFailure::runtime(format!("failed recording CLI AI commit audit event: {err}"))
        })
}

fn sum_trace_tokens(traces: &[p2a_ai::HealRoundTrace]) -> u32 {
    traces.iter().fold(0u32, |acc, trace| {
        let io_sum = trace
            .usage
            .input_tokens
            .unwrap_or(0)
            .saturating_add(trace.usage.output_tokens.unwrap_or(0));
        acc.saturating_add(io_sum.max(trace.usage.total_tokens.unwrap_or(0)))
    })
}

fn emit_unready_preview_error(
    preview: &AiProposalPreview,
    safe_provenance: &serde_json::Value,
    cumulative_tokens: u32,
    json_report: bool,
) -> CliFailure {
    if json_report {
        let report = serde_json::json!({
            "status": preview.status,
            "provenance": safe_provenance,
            "rounds_used": preview.rounds_used,
            "validation_errors": preview.validation.errors().count(),
            "proposed_document": preview.proposed_document,
            "pass1_document": preview.pass1_document,
            "traces": preview.traces,
            "validation": preview.validation,
            "cumulative_tokens": cumulative_tokens,
            "committed": false,
        });
        if let Ok(pretty) = serde_json::to_string_pretty(&report) {
            println!("{pretty}");
        }
    }
    CliFailure::validation(format!(
        "AI proposal did not pass validation/edit-gate (status={:?}, rounds={}); nothing committed",
        preview.status, preview.rounds_used
    ))
}

pub(super) fn emit_ai_dry_run_preview(
    quiet: bool,
    target_doc_id: Option<&str>,
    preview: &AiProposalPreview,
    source_digest: Option<&str>,
    out_path: Option<&Path>,
    json_report: bool,
) -> Result<(), CliFailure> {
    print_proposal_diagnostics(preview, quiet);
    let cumulative_tokens = sum_trace_tokens(&preview.traces);
    let safe_provenance = redacted_provenance_json(&preview.provenance);
    if preview.status != SemanticHealStatus::ReadyForApproval {
        return Err(emit_unready_preview_error(
            preview,
            &safe_provenance,
            cumulative_tokens,
            json_report,
        ));
    }
    if json_report {
        let mut report = serde_json::json!({
            "status": preview.status,
            "provenance": safe_provenance,
            "rounds_used": preview.rounds_used,
            "diff": preview.diff,
            "proposed_document": preview.proposed_document,
            "pass1_document": preview.pass1_document,
            "traces": preview.traces,
            "validation": preview.validation,
            "cumulative_tokens": cumulative_tokens,
            "requires_approval": preview.requires_approval,
            "committed": false,
            "dry_run": true,
        });
        attach_long_spec_report_fields(&mut report, preview, source_digest);
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if target_doc_id.is_none() {
        if let Some(doc) = preview.proposed_document.as_ref() {
            let serialized = match out_path {
                Some(path) => serialize_canonical_for_path(doc, path)?,
                None => to_canonical_yaml(doc).map_err(|err| {
                    CliFailure::runtime(format!("failed serializing document: {err}"))
                })?,
            };
            print!("{serialized}");
        } else {
            println!(
                "Dry-run generate preview (nothing committed): validation errors={} warnings={}",
                preview.validation.errors().count(),
                preview.validation.warnings().count()
            );
        }
    } else if let Some(diff) = &preview.diff {
        println!(
            "Dry-run edit preview (nothing committed): {}",
            diff.patch_summary
        );
        for line in &diff.bullet_lines {
            println!("  {line}");
        }
        println!(
            "Validation: errors={} warnings={}",
            preview.validation.errors().count(),
            preview.validation.warnings().count()
        );
    } else {
        println!(
            "Dry-run edit preview (nothing committed): validation errors={} warnings={}",
            preview.validation.errors().count(),
            preview.validation.warnings().count()
        );
    }
    Ok(())
}

pub(super) fn handle_ai_preview_output(ctx: &AiPreviewCommitContext<'_>) -> Result<(), CliFailure> {
    let services = ctx.runtime.services().as_ref();
    print_proposal_diagnostics(ctx.preview, ctx.runtime.is_quiet());
    let cumulative_tokens = sum_trace_tokens(&ctx.preview.traces);
    let safe_provenance = redacted_provenance_json(&ctx.preview.provenance);

    if ctx.preview.status != SemanticHealStatus::ReadyForApproval {
        return Err(emit_unready_preview_error(
            ctx.preview,
            &safe_provenance,
            cumulative_tokens,
            ctx.json_report,
        ));
    }

    if let Some(flag) = ctx.cancel {
        ensure_not_cancelled_before_commit(flag, ctx.hit_deadline)?;
    }
    evaluate_policy_and_confirm(services, ctx.preview, ctx.yes)?;
    if let Some(flag) = ctx.cancel {
        ensure_not_cancelled_before_commit(flag, ctx.hit_deadline)?;
    }

    let base_doc = resolve_edit_gate_base_doc(services, ctx)?;
    let token = services
        .ai_architect()
        .issue_signed_ai_token(ctx.preview, ApprovalActor::CliUser)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let committed = if let (Some(doc_id), None) = (ctx.target_doc_id, ctx.out_path) {
        let (c, _) = services
            .ai_architect()
            .commit_approved_proposal(CommitApprovedProposalInput {
                document_id: doc_id,
                preview: ctx.preview,
                expected_revision: ctx.preview.provenance.base_document_revision,
                expected_topology_fingerprint: ctx
                    .preview
                    .provenance
                    .base_topology_fingerprint
                    .clone(),
                actor: ApprovalActor::CliUser,
                approval_token: Some(token),
                now_epoch_secs: ctx.now_epoch_secs,
            })
            .map_err(|err| CliFailure::from_application_error(&err))?;
        c
    } else {
        let c = services
            .ai_architect()
            .commit_ai_proposal_stateless(
                &base_doc,
                ctx.preview,
                &CommitProposalRequest {
                    expected_document_revision: ctx.preview.provenance.base_document_revision,
                    expected_topology_fingerprint: ctx
                        .preview
                        .provenance
                        .base_topology_fingerprint
                        .clone(),
                    actor: ApprovalActor::CliUser,
                    approval_token: Some(token),
                    now_epoch_secs: ctx.now_epoch_secs,
                },
            )
            .map_err(|err| CliFailure::from_application_error(&err))?;
        if let Some(save_id) = ctx.save_doc_id {
            let mut to_save = c.document.clone();
            to_save.meta.id = save_id.to_string();
            services
                .document_commands()
                .import_or_replace_document(
                    to_save,
                    None,
                    &ApprovalActor::CliUser,
                    "Generated via CLI AI",
                    ctx.now_epoch_secs,
                )
                .map_err(|err| CliFailure::from_application_error(&err))?;
        }
        c
    };

    if let Some(target) = ctx.out_path {
        let serialized = serialize_canonical_for_path(&committed.document, target)?;
        ctx.runtime
            .output_writer()
            .write_file_atomic(target, serialized.as_bytes())?;
    } else if ctx.save_doc_id.is_none() && ctx.target_doc_id.is_none() && !ctx.json_report {
        let yaml = to_canonical_yaml(&committed.document)
            .map_err(|err| CliFailure::runtime(format!("failed serializing document: {err}")))?;
        print!("{yaml}");
    }

    if ctx.target_doc_id.is_none() || ctx.out_path.is_some() {
        record_cli_commit_audit(services, &committed, ctx)?;
    }

    if ctx.json_report {
        let mut report = serde_json::json!({
            "status": ctx.preview.status,
            "provenance": safe_provenance,
            "rounds_used": ctx.preview.rounds_used,
            "diff": ctx.preview.diff,
            "audit_event": redacted_audit_event_json(&committed.audit_event),
            "committed": true,
        });
        attach_long_spec_report_fields(&mut report, ctx.preview, ctx.source_digest);
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
