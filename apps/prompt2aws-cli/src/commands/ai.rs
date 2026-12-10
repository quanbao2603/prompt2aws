//! `generate` and `edit` AI CLI subcommands with PolicyPort approval, Edit Gate CAS check,
//! cryptographic HMAC approval token signing, and persistent audit logging (`AGENTS.md` §7 & §16.0).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use clap::Args;
use p2a_ai::{AiEgressPolicy, SemanticHealConfig};
use p2a_application::{
    GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest, ResolvedAiProvider,
};
use p2a_layout::LayoutOptions;
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::AiSelection;

use crate::commands::ai_commit::{handle_ai_preview_output, AiPreviewCommitContext};
use crate::commands::ai_long_spec::{resolve_cli_prompt, SpecModeArg};
use crate::commands::input::{read_safe_prompt_file, InputTarget};
use crate::commands::output::load_document_with_global;
use crate::commands::progress::{run_cancellable_async, StderrProgressSink};
use crate::commands::vision_image::load_cli_image_attachment;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliRuntime, CliRuntimeOptions};

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum AiProviderArg {
    Openai,
    #[value(alias = "openai_compatible")]
    OpenaiCompatible,
    #[value(alias = "anthropic_compatible")]
    AnthropicCompatible,
    Gemini,
    Ollama,
    Bedrock,
    Mock,
}

impl AiProviderArg {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::OpenaiCompatible => "openai_compatible",
            Self::AnthropicCompatible => "anthropic_compatible",
            Self::Gemini => "gemini",
            Self::Ollama => "ollama",
            Self::Bedrock => "bedrock",
            Self::Mock => "mock",
        }
    }
}

#[derive(Debug, Args)]
pub struct CommonAiArgs {
    /// Saved model profile ID from workspace SQLite / keyring.
    #[arg(long)]
    pub profile: Option<String>,
    /// AI provider adapter to invoke (defaults to `mock` when `--profile` is omitted).
    #[arg(long, value_enum)]
    pub provider: Option<AiProviderArg>,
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
    /// Emit machine-readable JSON summary to stdout.
    #[arg(long)]
    pub json_report: bool,
}

#[derive(Debug, Args)]
pub struct GenerateArgs {
    /// Architecture prompt (secrets are automatically redacted before outbound calls).
    pub prompt: Option<String>,
    /// Read architecture specification from a .md or .txt file inside the workspace (<= 1 MiB).
    #[arg(long)]
    pub prompt_file: Option<PathBuf>,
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
    /// Read edit instruction from a workspace-relative `.md` or `.txt` file.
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

fn resolve_cli_provider(
    runtime: &CliRuntime,
    common: &CommonAiArgs,
) -> Result<ResolvedAiProvider, CliFailure> {
    if common.profile.is_some() && common.provider.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --profile with --provider override; pass --profile or --provider",
        ));
    }
    let provider_str = if common.profile.is_some() {
        None
    } else {
        Some(
            common
                .provider
                .unwrap_or(AiProviderArg::Mock)
                .as_str()
                .to_string(),
        )
    };
    runtime
        .services
        .models
        .resolve_provider_for_request(ResolveAiProviderRequest {
            model_profile_id: common.profile.clone(),
            provider: provider_str,
            model: common.model.clone(),
            ollama_endpoint: common.ollama_endpoint.clone(),
            custom_base_url: common.base_url.clone(),
            aws_region: None,
        })
        .map_err(|err| CliFailure::from_application_error(&err))
}

pub fn run_generate(
    args: GenerateArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let resolved_prompt = resolve_cli_prompt(args.prompt, args.prompt_file.as_deref())?;
    let image_attachments = match args.common.image.as_deref() {
        Some(path) => vec![load_cli_image_attachment(path)?],
        None => Vec::new(),
    };
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::for_ai(global, args.common.dry_run))?;
    if !args.common.dry_run {
        if let Some(target) = args.out.as_deref() {
            runtime.prepare_output_file(
                target,
                args.common.yes,
                false,
                "write generated architecture document",
            )?;
        }
    }
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let doc_id = args
        .save_doc
        .clone()
        .unwrap_or_else(|| "generated-architecture".to_string());
    let now = unix_now_secs();
    let req = GenerateTopologyRequest {
        document_id: doc_id,
        document_title: "Generated AWS Architecture".to_string(),
        page_id: "page_main".to_string(),
        page_name: "Main Architecture".to_string(),
        user_prompt: resolved_prompt.text,
        request_id: format!("cli-gen-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: args.common.max_heal,
            model: resolved.effective_model,
            egress_policy: AiEgressPolicy::unbounded_tokens(),
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        spec_mode: args.spec_mode.into_mode(),
        max_pages: args.max_pages,
        deadline_ms: args.deadline_ms,
        prompt_source_digest: Some(resolved_prompt.source_digest.clone()),
        ..Default::default()
    };
    let progress = StderrProgressSink::new(runtime.is_quiet());
    let (preview, cancel, hit_deadline) =
        run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let services = &runtime.services;
            let provider = resolved.provider.as_ref();
            let req_ref = &req;
            let progress_ref = &progress;
            async move {
                let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
                services
                    .generate_topology_with_progress(provider, req_ref, cancel_ref, progress_ref)
                    .await
            }
        })?;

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
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
        cancel: Some(cancel.as_ref()),
        hit_deadline: hit_deadline.load(Ordering::SeqCst),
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

pub fn run_edit(
    args: EditArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let (target, inline_prompt) = split_edit_target_and_prompt(&args)?;
    let prompt_text = match (inline_prompt, args.prompt_file.as_deref()) {
        (Some(_), Some(_)) => {
            return Err(CliFailure::validation(
                "cannot supply both inline <PROMPT> and --prompt-file; pass only one",
            ));
        }
        (None, None) => {
            return Err(CliFailure::validation(
                "either <PROMPT> or --prompt-file <PATH> is required",
            ));
        }
        (Some(p), None) => p,
        (None, Some(path)) => read_safe_prompt_file(path)?,
    };
    let is_stdin = matches!(target, InputTarget::Stdin);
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
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::for_ai(global, args.common.dry_run))?;
    if !args.common.dry_run {
        if let Some(out) = args.out.as_deref() {
            runtime.prepare_output_file(out, args.common.yes, false, "write edited document")?;
        }
    }
    let resolved = resolve_cli_provider(&runtime, &args.common)?;
    let now = unix_now_secs();
    let req = PatchTopologyRequest {
        page_id: target_page,
        user_prompt: prompt_text,
        selection,
        request_id: format!("cli-edit-{now}"),
        actor: ApprovalActor::CliUser,
        now_epoch_secs: now,
        ttl_secs: 900,
        heal_config: SemanticHealConfig {
            max_heal_rounds: args.common.max_heal,
            model: resolved.effective_model,
            egress_policy: AiEgressPolicy::unbounded_tokens(),
            image_attachments,
            ..Default::default()
        },
        layout_options: LayoutOptions::default(),
        history_context: Vec::new(),
    };
    let progress = StderrProgressSink::new(runtime.is_quiet());
    let (preview, cancel, hit_deadline) =
        run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let services = &runtime.services;
            let provider = resolved.provider.as_ref();
            let doc_ref = &current_doc;
            let req_ref = &req;
            let progress_ref = &progress;
            async move {
                let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
                services
                    .patch_topology_with_progress(
                        provider,
                        doc_ref,
                        req_ref,
                        cancel_ref,
                        progress_ref,
                    )
                    .await
            }
        })?;

    let (edit_source_path, target_doc_id, out_path) = match target {
        InputTarget::File(p) => (Some(p), None, args.out.as_deref().or(Some(p))),
        InputTarget::Stdin => (None, None, args.out.as_deref()),
        InputTarget::Doc(id) => (None, Some(id), args.out.as_deref()),
    };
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
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
        cancel: Some(cancel.as_ref()),
        hit_deadline: hit_deadline.load(Ordering::SeqCst),
    })
}
