//! Proposal approval, commit, and rejection commands (`proposals approve`, `proposals reject`).

use p2a_application::{
    DecideProposalCasRequest, McpProposalDecision, McpProposalDecisionOutcome,
    ProposalInspectionSummary,
};
use p2a_ports::ApprovalActor;

use super::{check_read_existing_db_ready, ApproveProposalArgs, RejectProposalArgs};
use crate::commands::format_utils::format_utc_iso_and_ttl;
use crate::commands::output::confirm_or_require_yes;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntimeOptions};

fn generate_csprng_nonce() -> Result<String, CliFailure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|err| CliFailure::runtime(format!("OS CSPRNG failed generating nonce: {err}")))?;
    Ok(hex::encode(bytes))
}

fn confirm_proposal_prompt(
    summary: &ProposalInspectionSummary,
    action: &str,
    yes: bool,
    now_secs: u64,
    suppress_stderr: bool,
) -> Result<(), CliFailure> {
    if !suppress_stderr {
        eprintln!(
            "Proposal '{}' | kind={} | target={} (rev {}) | proposer={} | expires={}",
            summary.proposal_id,
            summary.kind,
            summary.target_document_id,
            summary.base_revision,
            summary.proposer_actor.as_deref().unwrap_or("unknown"),
            summary.expires_at_epoch_secs.map_or_else(
                || "none".to_string(),
                |v| format_utc_iso_and_ttl(v, now_secs)
            )
        );
        if summary.kind == "mcp_delete_request" {
            eprintln!("WARNING: destructive document deletion!");
        }
    }
    confirm_or_require_yes(
        yes,
        &format!("{action} proposal '{}'?", summary.proposal_id),
    )
}

pub(super) fn run_approve(
    args: ApproveProposalArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_read_existing_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = ro
        .services
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let verb = if args.mark_only {
        "Mark approved"
    } else {
        "Approve and commit"
    };
    confirm_proposal_prompt(&summary, verb, args.yes, now, global.suppress_stderr_text())?;

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let nonce = generate_csprng_nonce()?;
    let decision = if args.mark_only {
        McpProposalDecision::MarkApproved { nonce }
    } else {
        McpProposalDecision::ApproveAndCommit {
            approval_token: None,
            fallback_nonce: Some(nonce),
        }
    };

    let outcome = runtime
        .services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: args.proposal_id.clone(),
            document_id: args.doc.clone(),
            decision,
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: args.expected_revision,
            expected_state_revision: Some(summary.state_revision),
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let view = match &outcome {
        McpProposalDecisionOutcome::MarkedApproved { proposal_id, .. } => serde_json::json!({
            "outcome": "approved_by_human",
            "proposal_id": proposal_id,
            "status": "approved_by_human",
        }),
        McpProposalDecisionOutcome::Committed(c) => serde_json::json!({
            "outcome": "committed",
            "proposal_id": c.proposal_id,
            "document_id": c.summary.id,
            "document_revision": c.summary.document_revision,
            "version_id": c.version.version_id,
        }),
        McpProposalDecisionOutcome::Applied(a) => serde_json::json!({
            "outcome": "applied",
            "proposal_id": a.proposal_id,
            "kind": a.kind,
            "status": a.status,
            "document_id": a.document_id,
            "document_revision": a.document_revision,
            "written_rel_paths": a.written_rel_paths,
            "summary": a.summary,
        }),
        McpProposalDecisionOutcome::Rejected { proposal_id } => serde_json::json!({
            "outcome": "rejected",
            "proposal_id": proposal_id,
        }),
    };

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&view)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!(
            "Proposal '{}' -> {}",
            args.proposal_id,
            view["outcome"].as_str().unwrap_or("done")
        );
    }
    Ok(())
}

pub(super) fn run_reject(
    args: RejectProposalArgs,
    global: &GlobalCliArgs,
) -> Result<(), CliFailure> {
    let ro = composition::build_cli_runtime(CliRuntimeOptions::read_existing(global))?;
    if !check_read_existing_db_ready(&ro)? {
        return Err(CliFailure::runtime(format!(
            "proposal '{}' not found (workspace database not initialized)",
            args.proposal_id
        )));
    }
    let now = unix_now_secs();
    let summary = ro
        .services
        .get_proposal_summary(&args.proposal_id, args.doc.as_deref(), now)
        .map_err(|err| CliFailure::from_application_error(&err))?;

    confirm_proposal_prompt(
        &summary,
        "Reject",
        args.yes,
        now,
        global.suppress_stderr_text(),
    )?;

    let runtime = composition::build_cli_runtime(CliRuntimeOptions::workspace_write(global))?;
    let outcome = runtime
        .services
        .decide_proposal_cas(DecideProposalCasRequest {
            proposal_id: args.proposal_id.clone(),
            document_id: args.doc,
            decision: McpProposalDecision::Reject,
            reviewer_actor: ApprovalActor::CliUser,
            expected_document_revision: None,
            expected_state_revision: Some(summary.state_revision),
            now_epoch_secs: now,
        })
        .map_err(|err| CliFailure::from_application_error(&err))?;

    if args.json {
        println!(
            "{}",
            serde_json::to_string_pretty(&outcome)
                .map_err(|err| CliFailure::runtime(err.to_string()))?
        );
    } else {
        println!("Proposal '{}' rejected.", args.proposal_id);
    }
    Ok(())
}
