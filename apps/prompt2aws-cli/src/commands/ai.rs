//! `generate` and `edit` AI CLI subcommands with PolicyPort approval, Edit Gate CAS check,
//! cryptographic HMAC approval token signing, and persistent audit logging (`AGENTS.md` §7 & §16.0).

use std::path::{Path, PathBuf};

use clap::Args;
use p2a_ai::{NoopProgressSink, SemanticHealConfig};
use p2a_application::{
    GenerateTopologyRequest, PatchTopologyRequest, ResolveAiProviderRequest, ResolvedAiProvider,
};
use p2a_layout::LayoutOptions;
use p2a_ports::{ApprovalActor, NeverCancelled};
use p2a_schema::AiSelection;

use crate::commands::ai_commit::{handle_ai_preview_output, AiPreviewCommitContext};
use crate::commands::ai_long_spec::{resolve_cli_prompt, run_with_deadline_cancel, SpecModeArg};
use crate::commands::output::load_document;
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
    #[command(flatten)]
    pub common: CommonAiArgs,
}

#[derive(Debug, Args)]
pub struct EditArgs {
    /// Path to the existing .p2a.yaml or .p2a.json document (or `-` with `--dry-run`).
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
    let now = unix_now_secs();
    let req = GenerateTopologyRequest {
        document_id: "generated-architecture".to_string(),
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
    let preview = run_with_deadline_cancel(tokio_rt, args.deadline_ms, |cancel| {
        let services = &runtime.services;
        let provider = resolved.provider.as_ref();
        let req_ref = &req;
        async move {
            services
                .generate_topology_with_progress(
                    provider,
                    req_ref,
                    cancel.as_ref(),
                    &NoopProgressSink,
                )
                .await
        }
    })?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: None,
        edit_source_path: None,
        preview: &preview,
        source_digest: Some(&resolved_prompt.source_digest),
        out_path: args.out.as_deref(),
        yes: args.common.yes,
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
    })
}

pub fn run_edit(
    args: EditArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let is_stdin = args.file == Path::new("-");
    if is_stdin && !args.common.dry_run {
        return Err(CliFailure::runtime(
            "cannot commit in-place edit when reading from stdin '-'; pass --dry-run or a file path",
        ));
    }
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
    let runtime =
        composition::build_cli_runtime(CliRuntimeOptions::for_ai(global, args.common.dry_run))?;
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
        .map_err(|err| CliFailure::from_application_error(&err))?;

    handle_ai_preview_output(&AiPreviewCommitContext {
        runtime: &runtime,
        existing_doc: Some(&current_doc),
        edit_source_path: if is_stdin { None } else { Some(&args.file) },
        preview: &preview,
        source_digest: None,
        out_path: if is_stdin { None } else { Some(&args.file) },
        yes: args.common.yes,
        dry_run: args.common.dry_run,
        json_report: args.common.json_report,
        now_epoch_secs: now,
    })
}
