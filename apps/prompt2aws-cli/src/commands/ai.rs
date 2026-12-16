//! `generate` and `edit` AI CLI subcommands with PolicyPort approval, Edit Gate CAS check,
//! cryptographic HMAC approval token signing, and persistent audit logging (`AGENTS.md` §7 & §16.0).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use clap::Args;
use p2a_ai::{AiEgressPolicy, SemanticHealConfig};
use p2a_application::{
    AiProposalPreview, GenerateTopologyRequest, PatchTopologyRequest, ResolvedAiProvider,
};
use p2a_layout::LayoutOptions;
use p2a_ports::{AiImageAttachment, ApprovalActor, AtomicCancelFlag, CancellationCheck};
use p2a_schema::{AiSelection, ArchitectureDocument};

use crate::commands::ai_commit::{
    emit_ai_dry_run_preview, handle_ai_preview_output, AiPreviewCommitContext,
};
use crate::commands::ai_long_spec::{
    resolve_cli_prompt, resolve_provider_opts, CliProviderResolveRequest, SpecModeArg,
};
pub use crate::commands::ai_long_spec::{AiProviderArg, CommonAiArgs};
use crate::commands::input::InputTarget;
use crate::commands::output::load_document_with_global;
use crate::commands::progress::{run_cancellable_async, StderrProgressSink};
use crate::commands::vision_image::load_cli_image_attachment;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess, CliWorkspaceReadAccess};

#[derive(Debug, Args)]
pub struct GenerateArgs {
    /// Architecture prompt (secrets are automatically redacted before outbound calls).
    pub prompt: Option<String>,
    /// Read architecture specification from a .md or .txt file inside the workspace (<= 1 MiB), or '-' for bounded stdin.
    #[arg(long)]
    pub prompt_file: Option<PathBuf>,
    /// Optional document title for the generated architecture.
    #[arg(long, default_value = "Generated AWS Architecture")]
    pub title: String,
    /// Long-spec synthesis mode: auto | standard | single_page | multi_page.
    #[arg(long, value_enum, default_value_t = SpecModeArg::Auto)]
    pub spec_mode: SpecModeArg,
    /// Maximum blueprint pages for multi-page synthesis (1..=4).
    #[arg(long)]
    pub max_pages: Option<u8>,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Output document path (.p2a.yaml).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Persist generated document into workspace SQLite DB as a new document ID (create-only).
    #[arg(long)]
    pub save_doc: Option<String>,
    #[command(flatten)]
    pub common: CommonAiArgs,
}

#[derive(Debug, Args)]
pub struct EditArgs {
    /// Document path / `-` (or edit instruction prompt when `--doc` is passed).
    #[arg(value_name = "FILE_OR_PROMPT")]
    pub first: Option<String>,
    /// Edit instruction prompt when `<FILE>` or `-` is given first.
    #[arg(value_name = "PROMPT")]
    pub second: Option<String>,
    /// Document ID in the local workspace SQLite database.
    #[arg(long, value_name = "ID")]
    pub doc: Option<String>,
    /// Read edit instruction from a workspace-relative `.md` or `.txt` file, or '-' for bounded stdin.
    #[arg(long)]
    pub prompt_file: Option<PathBuf>,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Optional output file path (keeps source file unmodified when specified).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Target page ID (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Comma-separated selected node IDs for targeted context.
    #[arg(long)]
    pub select: Option<String>,
    #[command(flatten)]
    pub common: CommonAiArgs,
}

fn resolve_cli_provider<R: CliWorkspaceReadAccess>(
    runtime: &R,
    common: &CommonAiArgs,
) -> Result<ResolvedAiProvider, CliFailure> {
    resolve_provider_opts(runtime, CliProviderResolveRequest::from(common))
}

pub(super) fn build_generate_request(
    args: &GenerateArgs,
    prompt_text: String,
    source_digest: String,
    image_attachments: Vec<AiImageAttachment>,
    resolved: &ResolvedAiProvider,
    now: u64,
) -> GenerateTopologyRequest {
    let doc_id = args
        .save_doc
        .clone()
        .unwrap_or_else(|| "generated-architecture".to_string());
    let doc_title = {
        let trimmed = args.title.trim();
        if trimmed.is_empty() {
            "Generated AWS Architecture".to_string()
        } else {
            trimmed.to_string()
        }
    };
    GenerateTopologyRequest {
        document_id: doc_id,
        document_title: doc_title,
        page_id: "page_main".to_string(),
        page_name: "Main Architecture".to_string(),
        user_prompt: prompt_text,
        request_id: format!("cli-gen-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: args.common.max_heal,
            max_output_tokens: args
                .common
                .max_output_tokens
                .or(resolved.max_output_tokens)
                .unwrap_or_else(|| SemanticHealConfig::default().max_output_tokens),
            model: resolved.effective_model.clone(),
            egress_policy: AiEgressPolicy::unbounded_tokens(),
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        spec_mode: args.spec_mode.into_mode(),
        max_pages: args.max_pages,
        deadline_ms: args.deadline_ms,
        prompt_source_digest: Some(source_digest),
        ..Default::default()
    }
}

fn run_generate_preview(
    tokio_rt: &tokio::runtime::Runtime,
    deadline_ms: Option<u64>,
    runtime: &dyn CliReadAccess,
    resolved: &ResolvedAiProvider,
    req: &GenerateTopologyRequest,
) -> Result<(AiProposalPreview, Arc<AtomicCancelFlag>, bool), CliFailure> {
    let progress = StderrProgressSink::new(runtime.is_quiet());
    let (preview, cancel, hit_deadline) = run_cancellable_async(tokio_rt, deadline_ms, |cancel| {
        let provider = resolved.provider.as_ref();
        let progress_ref = &progress;
        async move {
            let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
            runtime
                .read_services()
                .generate_topology_with_progress(provider, req, cancel_ref, progress_ref)
                .await
        }
    })?;
    Ok((preview, cancel, hit_deadline.load(Ordering::SeqCst)))
}

pub fn run_generate(
    args: GenerateArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let resolved_prompt = resolve_cli_prompt(args.prompt.clone(), args.prompt_file.as_deref())?;
    let image_attachments = match args.common.image.as_deref() {
        Some(path) => vec![load_cli_image_attachment(path)?],
        None => Vec::new(),
    };
    let now = unix_now_secs();
    if args.common.dry_run {
        let runtime = composition::build_read_only_runtime(global)?;
        let resolved = resolve_cli_provider(&runtime, &args.common)?;
        let req = build_generate_request(
            &args,
            resolved_prompt.text,
            resolved_prompt.source_digest.clone(),
            image_attachments,
            &resolved,
            now,
        );
        let (preview, _, _) =
            run_generate_preview(tokio_rt, args.deadline_ms, &runtime, &resolved, &req)?;
        return emit_ai_dry_run_preview(
            runtime.is_quiet(),
            None,
            &preview,
            Some(&resolved_prompt.source_digest),
            args.out.as_deref(),
            args.common.json_report,
        );
    }

    let runtime = composition::build_writable_runtime(global)?;
    if let Some(target) = args.out.as_deref() {
        runtime.output_writer().prepare_output_file(
            target,
            args.common.yes,
            false,
            "write generated architecture document",
        )?;
    }
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let req = build_generate_request(
        &args,
        resolved_prompt.text,
        resolved_prompt.source_digest.clone(),
        image_attachments,
        &resolved,
        now,
    );
    let (preview, cancel, hit_deadline) =
        run_generate_preview(tokio_rt, args.deadline_ms, &runtime, &resolved, &req)?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: None,
        edit_source_path: None,
        target_doc_id: None,
        save_doc_id: args.save_doc.as_deref(),
        preview: &preview,
        source_digest: Some(&resolved_prompt.source_digest),
        out_path: args.out.as_deref(),
        yes: args.common.yes,
        json_report: args.common.json_report,
        now_epoch_secs: now,
        cancel: Some(cancel.as_ref()),
        hit_deadline,
    })
}

fn split_edit_target_and_prompt(
    args: &EditArgs,
) -> Result<(InputTarget<'_>, Option<String>), CliFailure> {
    if let Some(doc_id) = args.doc.as_deref() {
        let trimmed = doc_id.trim();
        if trimmed.is_empty() {
            return Err(CliFailure::runtime("--doc <ID> must not be empty"));
        }
        if args.second.is_some() {
            return Err(CliFailure::runtime(
                "cannot combine --doc with positional <FILE>",
            ));
        }
        return Ok((InputTarget::Doc(trimmed), args.first.clone()));
    }
    let Some(first) = args.first.as_deref() else {
        return Err(CliFailure::runtime(
            "an input document (<FILE>, '-', or --doc <ID>) is required",
        ));
    };
    let target = if first == "-" {
        InputTarget::Stdin
    } else {
        InputTarget::File(Path::new(first))
    };
    Ok((target, args.second.clone()))
}

pub(super) fn build_edit_request(
    target_page: String,
    prompt_text: String,
    selection: AiSelection,
    common: &CommonAiArgs,
    image_attachments: Vec<AiImageAttachment>,
    resolved: &ResolvedAiProvider,
    now: u64,
) -> PatchTopologyRequest {
    PatchTopologyRequest {
        page_id: target_page,
        user_prompt: prompt_text,
        selection,
        request_id: format!("cli-edit-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: common.max_heal,
            max_output_tokens: common
                .max_output_tokens
                .or(resolved.max_output_tokens)
                .unwrap_or_else(|| SemanticHealConfig::default().max_output_tokens),
            model: resolved.effective_model.clone(),
            egress_policy: AiEgressPolicy::unbounded_tokens(),
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        history_context: Vec::new(),
    }
}

fn run_edit_preview(
    tokio_rt: &tokio::runtime::Runtime,
    deadline_ms: Option<u64>,
    runtime: &dyn CliReadAccess,
    resolved: &ResolvedAiProvider,
    current_doc: &ArchitectureDocument,
    req: &PatchTopologyRequest,
) -> Result<(AiProposalPreview, Arc<AtomicCancelFlag>, bool), CliFailure> {
    let progress = StderrProgressSink::new(runtime.is_quiet());
    let (preview, cancel, hit_deadline) = run_cancellable_async(tokio_rt, deadline_ms, |cancel| {
        let provider = resolved.provider.as_ref();
        let progress_ref = &progress;
        async move {
            let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
            runtime
                .read_services()
                .patch_topology_with_progress(provider, current_doc, req, cancel_ref, progress_ref)
                .await
        }
    })?;
    Ok((preview, cancel, hit_deadline.load(Ordering::SeqCst)))
}

pub fn run_edit(
    args: EditArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let (target, inline_prompt) = split_edit_target_and_prompt(&args)?;
    let is_stdin = matches!(target, InputTarget::Stdin);
    if is_stdin && args.prompt_file.as_deref() == Some(Path::new("-")) {
        return Err(CliFailure::usage(
            "cannot read both document target '-' and --prompt-file '-' from stdin",
        ));
    }
    let prompt_text = resolve_cli_prompt(inline_prompt, args.prompt_file.as_deref())?.text;
    if is_stdin && !args.common.dry_run && args.out.is_none() {
        return Err(CliFailure::runtime(
            "cannot commit in-place edit when reading from stdin '-'; pass --dry-run or --out <FILE>",
        ));
    }
    let image_attachments = match args.common.image.as_deref() {
        Some(path) => vec![load_cli_image_attachment(path)?],
        None => Vec::new(),
    };
    let current_doc = load_document_with_global(target, global)?;
    let target_page = args.page.clone().unwrap_or_else(|| {
        current_doc
            .pages
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "page_main".to_string())
    });
    let mut selection = AiSelection::default();
    if let Some(sel) = args.select.as_deref() {
        selection.node_ids = sel
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
    }
    let now = unix_now_secs();
    let (edit_source_path, target_doc_id, out_path) = match target {
        InputTarget::File(p) => (Some(p), None, args.out.as_deref().or(Some(p))),
        InputTarget::Stdin => (None, None, args.out.as_deref()),
        InputTarget::Doc(id) => (None, Some(id), args.out.as_deref()),
    };
    if args.common.dry_run {
        let runtime = composition::build_read_only_runtime(global)?;
        let resolved = resolve_cli_provider(&runtime, &args.common)?;
        let req = build_edit_request(
            target_page,
            prompt_text,
            selection,
            &args.common,
            image_attachments,
            &resolved,
            now,
        );
        let (preview, _, _) = run_edit_preview(
            tokio_rt,
            args.deadline_ms,
            &runtime,
            &resolved,
            &current_doc,
            &req,
        )?;
        return emit_ai_dry_run_preview(
            runtime.is_quiet(),
            target_doc_id,
            &preview,
            None,
            out_path,
            args.common.json_report,
        );
    }

    let runtime = composition::build_writable_runtime(global)?;
    if let Some(out) = args.out.as_deref() {
        runtime.output_writer().prepare_output_file(
            out,
            args.common.yes,
            false,
            "write edited document",
        )?;
    }
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let req = build_edit_request(
        target_page,
        prompt_text,
        selection,
        &args.common,
        image_attachments,
        &resolved,
        now,
    );
    let (preview, cancel, hit_deadline) = run_edit_preview(
        tokio_rt,
        args.deadline_ms,
        &runtime,
        &resolved,
        &current_doc,
        &req,
    )?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: Some(&current_doc),
        edit_source_path,
        target_doc_id,
        save_doc_id: None,
        preview: &preview,
        source_digest: None,
        out_path,
        yes: args.common.yes,
        json_report: args.common.json_report,
        now_epoch_secs: now,
        cancel: Some(cancel.as_ref()),
        hit_deadline,
    })
}
