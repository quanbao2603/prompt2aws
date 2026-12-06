//! `generate` and `edit` AI CLI subcommands with PolicyPort approval, Edit Gate CAS check,
//! cryptographic HMAC approval token signing, and persistent audit logging (`AGENTS.md` §7 & §16.0).

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use clap::Args;
use p2a_ai::{NoopProgressSink, SemanticHealConfig, SemanticHealStatus};
use p2a_application::{
    AiArchitectureService, AiProposalPreview, AppServices, CommitProposalRequest,
    CommitProposalResult, GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest,
    ResolvedAiProvider,
};
use p2a_layout::LayoutOptions;
use p2a_ports::{ApprovalActor, AuditEventRecord, NeverCancelled, ProposedAction};
use p2a_schema::{fingerprint_topology, to_canonical_yaml, AiSelection, ArchitectureDocument};

use crate::commands::output::{
    build_ai_starter_document, load_document, print_proposal_diagnostics,
};
use crate::commands::vision_image::load_cli_image_attachment;
use crate::commands::{unix_now_secs, CliFailure};
use crate::composition::{self, AiProviderArg, CliRuntime, CliRuntimeOptions};

#[derive(Debug, Args)]
pub struct CommonAiArgs {
    /// AI provider adapter to invoke.
    #[arg(long, value_enum, default_value_t = AiProviderArg::Mock)]
    pub provider: AiProviderArg,
    /// Optional provider model override.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional local Ollama endpoint override (loopback only).
    #[arg(long)]
    pub ollama_endpoint: Option<String>,
    /// Optional custom base URL for openai-compatible or anthropic-compatible providers.
    #[arg(long)]
    pub base_url: Option<String>,
    /// Optional architecture diagram image attachment (.png, .jpg, .jpeg, .webp, <= 4 MiB).
    #[arg(long)]
    pub image: Option<PathBuf>,
    /// Maximum bounded self-healing rounds (1..=5).
    #[arg(long, default_value_t = 3)]
    pub max_heal: u8,
    /// Explicitly approve committing the validated proposal without interactive prompt.
    #[arg(long)]
    pub yes: bool,
    /// Preview diff, validation, and layout only without committing or writing files.
    #[arg(long)]
    pub dry_run: bool,
    /// Optional explicit catalog directory.
    #[arg(long)]
    pub catalog: Option<PathBuf>,
    /// Emit machine-readable JSON summary to stdout.
    #[arg(long)]
    pub json_report: bool,
}

#[derive(Debug, Args)]
pub struct GenerateArgs {
    /// Architecture prompt (secrets are automatically redacted before outbound calls).
    pub prompt: String,
    /// Output document path (.p2a.yaml).
    #[arg(long)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub common: CommonAiArgs,
}

#[derive(Debug, Args)]
pub struct EditArgs {
    /// Path to the existing .p2a.yaml or .p2a.json document.
    pub file: PathBuf,
    /// Edit instruction prompt.
    pub prompt: String,
    /// Target page ID (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Comma-separated selected node IDs for targeted context.
    #[arg(long)]
    pub select: Option<String>,
    #[command(flatten)]
    pub common: CommonAiArgs,
}

struct AiPreviewCommitContext<'a> {
    runtime: &'a CliRuntime,
    existing_doc: Option<&'a ArchitectureDocument>,
    edit_source_path: Option<&'a Path>,
    preview: &'a AiProposalPreview,
    out_path: Option<&'a Path>,
    yes: bool,
    dry_run: bool,
    json_report: bool,
    now_epoch_secs: u64,
}

fn resolve_cli_provider(
    runtime: &CliRuntime,
    common: &CommonAiArgs,
) -> Result<ResolvedAiProvider, CliFailure> {
    runtime
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: None,
            provider: Some(common.provider.as_str().to_string()),
            model: common.model.clone(),
            ollama_endpoint: common.ollama_endpoint.clone(),
            custom_base_url: common.base_url.clone(),
            aws_region: None,
        })
        .map_err(|err| CliFailure::runtime(err.to_string()))
}

pub fn run_generate(
    args: GenerateArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let image_attachments = match args.common.image.as_deref() {
        Some(path) => vec![load_cli_image_attachment(path)?],
        None => Vec::new(),
    };
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::for_ai(
        args.common.catalog.as_deref(),
        args.common.dry_run,
    ))
    .map_err(CliFailure::runtime)?;
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let now = unix_now_secs();
    let req = GenerateTopologyRequest {
        document_id: "generated-architecture".to_string(),
        document_title: "Generated AWS Architecture".to_string(),
        page_id: "page_main".to_string(),
        page_name: "Main Architecture".to_string(),
        user_prompt: args.prompt,
        request_id: format!("cli-gen-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: args.common.max_heal,
            model: resolved.effective_model,
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        ..Default::default()
    };
    let preview = tokio_rt
        .block_on(runtime.services.generate_topology_with_progress(
            resolved.provider.as_ref(),
            &req,
            &NeverCancelled,
            &NoopProgressSink,
        ))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: None,
        edit_source_path: None,
        preview: &preview,
        out_path: args.out.as_deref(),
        yes: args.common.yes,
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
    })
}

pub fn run_edit(args: EditArgs, tokio_rt: &tokio::runtime::Runtime) -> Result<(), CliFailure> {
    let image_attachments = match args.common.image.as_deref() {
        Some(path) => vec![load_cli_image_attachment(path)?],
        None => Vec::new(),
    };
    let current_doc = load_document(&args.file)?;
    let target_page = args.page.unwrap_or_else(|| {
        current_doc
            .pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "page_main".to_string())
    });
    let mut selection = AiSelection::default();
    if let Some(sel) = args.select {
        selection.node_ids = sel
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    }
    let runtime = composition::build_cli_runtime(CliRuntimeOptions::for_ai(
        args.common.catalog.as_deref(),
        args.common.dry_run,
    ))
    .map_err(CliFailure::runtime)?;
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let now = unix_now_secs();
    let req = PatchTopologyRequest {
        page_id: target_page,
        user_prompt: args.prompt,
        selection,
        request_id: format!("cli-edit-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: args.common.max_heal,
            model: resolved.effective_model,
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        history_context: Vec::new(),
    };
    let preview = tokio_rt
        .block_on(runtime.services.patch_topology_with_progress(
            resolved.provider.as_ref(),
            &current_doc,
            &req,
            &NeverCancelled,
            &NoopProgressSink,
        ))
        .map_err(|err| CliFailure::runtime(err.to_string()))?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: Some(&current_doc),
        edit_source_path: Some(&args.file),
        preview: &preview,
        out_path: Some(&args.file),
        yes: args.common.yes,
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
    })
}

fn generate_cli_event_id() -> Result<String, CliFailure> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(|err| {
        CliFailure::runtime(format!(
            "OS CSPRNG failed while generating audit event ID: {err}"
        ))
    })?;
    Ok(format!("cli_evt_{}", hex::encode(bytes)))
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
    let policy_decision = services
        .policy
        .evaluate_approval(&ApprovalActor::CliUser, &proposed_action);
    if policy_decision.is_denied() {
        return Err(CliFailure::validation(
            "approval policy denied committing this AI proposal",
        ));
    }

    let approved = if !policy_decision.requires_approval() || yes {
        true
    } else {
        eprint!("Apply this AI proposal? [y/N]: ");
        let _ = io::stderr().flush();
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|err| CliFailure::runtime(format!("failed reading confirmation: {err}")))?;
        matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
    };

    if !approved {
        return Err(CliFailure::validation(
            "proposal cancelled by user; nothing committed",
        ));
    }
    Ok(())
}

/// Wave R11 / P0-2 Edit Gate: for `edit`, RE-READ the target file from disk right before commit
/// and verify its live revision & topology_fingerprint still match the pre-LLM snapshot!
fn resolve_edit_gate_base_doc(
    ctx: &AiPreviewCommitContext<'_>,
) -> Result<ArchitectureDocument, CliFailure> {
    match (ctx.edit_source_path, ctx.existing_doc) {
        (Some(source_path), Some(pre_doc)) => {
            let live_disk_doc = load_document(source_path).map_err(|err| {
                CliFailure::validation(format!(
                    "Edit Gate failed re-reading '{}' from disk before commit: {err}",
                    source_path.display()
                ))
            })?;
            let live_disk_fp = fingerprint_topology(&live_disk_doc).map_err(|err| {
                CliFailure::runtime(format!(
                    "failed computing live disk topology fingerprint: {err}"
                ))
            })?;
            if live_disk_doc.document_revision != pre_doc.document_revision
                || live_disk_fp != ctx.preview.provenance.base_topology_fingerprint
            {
                return Err(CliFailure::validation(format!(
                    "Edit Gate Conflict: '{}' was modified on disk while AI proposal was in progress (expected revision={}, fingerprint={}; disk revision={}, fingerprint={}); nothing committed",
                    source_path.display(),
                    pre_doc.document_revision,
                    ctx.preview.provenance.base_topology_fingerprint,
                    live_disk_doc.document_revision,
                    live_disk_fp
                )));
            }
            Ok(live_disk_doc)
        }
        (None, Some(doc)) => Ok(doc.clone()),
        (_, None) => Ok(build_ai_starter_document(
            &ctx.preview.provenance.document_id,
            &ctx.preview.provenance.page_id,
        )),
    }
}

fn record_cli_commit_audit(
    services: &AppServices,
    committed: &CommitProposalResult,
    ctx: &AiPreviewCommitContext<'_>,
) -> Result<(), CliFailure> {
    let event_id = generate_cli_event_id()?;
    services
        .audit
        .record_event(&AuditEventRecord {
            event_id,
            document_id: Some(committed.document.meta.id.clone()),
            actor: ApprovalActor::CliUser.audit_label(),
            action: committed.audit_event.action.clone(),
            status: "succeeded".to_string(),
            details_redacted: serde_json::json!({
                "proposal_id": committed.audit_event.proposal_id,
                "from_revision": committed.audit_event.from_revision,
                "to_revision": committed.audit_event.to_revision,
                "topology_fingerprint": committed.audit_event.topology_fingerprint,
                "provider_id": committed.audit_event.provider_id,
                "model_id": committed.audit_event.model_id,
                "token_nonce": committed.audit_event.token_nonce,
                "explicit_cli_yes": ctx.yes,
                "output_path": ctx.out_path.map(|p| p.display().to_string()),
            }),
            created_at_epoch_secs: ctx.now_epoch_secs,
        })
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
        let round_tokens = io_sum.max(trace.usage.total_tokens.unwrap_or(0));
        acc.saturating_add(round_tokens)
    })
}

fn handle_ai_preview_output(ctx: &AiPreviewCommitContext<'_>) -> Result<(), CliFailure> {
    let services = ctx.runtime.services.as_ref();
    print_proposal_diagnostics(ctx.preview);
    let cumulative_tokens = sum_trace_tokens(&ctx.preview.traces);

    if ctx.preview.status != SemanticHealStatus::ReadyForApproval {
        if ctx.json_report {
            let report = serde_json::json!({
                "status": ctx.preview.status,
                "provenance": ctx.preview.provenance,
                "rounds_used": ctx.preview.rounds_used,
                "validation_errors": ctx.preview.validation.errors().count(),
                "proposed_document": ctx.preview.proposed_document,
                "pass1_document": ctx.preview.pass1_document,
                "traces": ctx.preview.traces,
                "validation": ctx.preview.validation,
                "cumulative_tokens": cumulative_tokens,
                "committed": false,
            });
            if let Ok(pretty) = serde_json::to_string_pretty(&report) {
                println!("{pretty}");
            }
        }
        return Err(CliFailure::validation(format!(
            "AI proposal did not pass validation/edit-gate (status={:?}, rounds={}); nothing committed",
            ctx.preview.status, ctx.preview.rounds_used
        )));
    }

    if ctx.dry_run {
        if ctx.json_report {
            let report = serde_json::json!({
                "status": ctx.preview.status,
                "provenance": ctx.preview.provenance,
                "rounds_used": ctx.preview.rounds_used,
                "diff": ctx.preview.diff,
                "proposed_document": ctx.preview.proposed_document,
                "pass1_document": ctx.preview.pass1_document,
                "traces": ctx.preview.traces,
                "validation": ctx.preview.validation,
                "cumulative_tokens": cumulative_tokens,
                "requires_approval": ctx.preview.requires_approval,
                "committed": false,
                "dry_run": true,
            });
            let pretty = serde_json::to_string_pretty(&report)
                .map_err(|err| CliFailure::runtime(err.to_string()))?;
            println!("{pretty}");
        }
        return Ok(());
    }

    evaluate_policy_and_confirm(services, ctx.preview, ctx.yes)?;
    let base_doc = resolve_edit_gate_base_doc(ctx)?;

    let token = services
        .issue_signed_ai_token(ctx.preview, ApprovalActor::CliUser)
        .map_err(|err| CliFailure::validation(err.to_string()))?;
    let snap = services.catalog.snapshot();
    let ai_svc = AiArchitectureService::new(&snap, services.policy.as_ref());
    let committed = ai_svc
        .commit_proposal(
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
            services.approval_verifier.as_ref(),
        )
        .map_err(|err| CliFailure::validation(err.to_string()))?;

    let yaml = to_canonical_yaml(&committed.document)
        .map_err(|err| CliFailure::runtime(format!("failed serializing document: {err}")))?;
    if let Some(target) = ctx.out_path {
        ctx.runtime
            .write_file_atomic(target, yaml.as_bytes())
            .map_err(CliFailure::runtime)?;
    } else if !ctx.json_report {
        print!("{yaml}");
    }

    record_cli_commit_audit(services, &committed, ctx)?;
    if ctx.json_report {
        let report = serde_json::json!({
            "status": ctx.preview.status,
            "provenance": ctx.preview.provenance,
            "rounds_used": ctx.preview.rounds_used,
            "diff": ctx.preview.diff,
            "audit_event": committed.audit_event,
            "committed": true,
        });
        let pretty = serde_json::to_string_pretty(&report)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    }
    Ok(())
}
