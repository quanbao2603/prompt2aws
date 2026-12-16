//! `ask` read-only AI Q&A CLI subcommand (`CLI-3`, zero DB/chat/run mutations).

use std::path::{Path, PathBuf};

use clap::Args;
use p2a_application::{
    AskArchitectureRequest, ResolvedAiProvider, MAX_ASK_CONTEXT_BYTES, MAX_ASK_PROMPT_BYTES,
};
use p2a_ports::{ApprovalActor, CancellationCheck};
use p2a_schema::ArchitectureDocument;

use crate::commands::ai::AiProviderArg;
use crate::commands::ai_long_spec::{resolve_provider_opts, CliProviderResolveRequest};
use crate::commands::input::{read_bounded_stdin_bytes, read_safe_prompt_file, InputTarget};
use crate::commands::models::ReasoningEffortArg;
use crate::commands::output::load_document_with_global;
use crate::commands::progress::{run_cancellable_async, StderrProgressSink};
use crate::commands::vision_image::load_cli_image_attachment;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess as _};

#[derive(Debug, Args)]
pub struct AskArgs {
    /// Document path / `-` (or question when `--doc` is passed).
    #[arg(value_name = "FILE_OR_QUESTION")]
    pub first: Option<String>,
    /// Question when `<FILE>` or `-` is passed as first positional argument.
    #[arg(value_name = "QUESTION")]
    pub second: Option<String>,
    /// Document ID in the local workspace SQLite database.
    #[arg(long, value_name = "ID")]
    pub doc: Option<String>,
    /// Read question from a workspace-relative `.md` or `.txt` file, or '-' for bounded stdin.
    #[arg(long)]
    pub prompt_file: Option<PathBuf>,
    /// Specific page ID to focus on (defaults to first page).
    #[arg(long)]
    pub page: Option<String>,
    /// Comma-separated selected node IDs for targeted context.
    #[arg(long)]
    pub select: Option<String>,
    /// Saved model profile ID (reads persistent DB/keyring via ReadExisting).
    #[arg(long)]
    pub profile: Option<String>,
    /// AI provider adapter (`openai | openai_compatible | anthropic_compatible | gemini | ollama | bedrock | mock`).
    #[arg(long, value_enum)]
    pub provider: Option<AiProviderArg>,
    /// Optional model override.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional local Ollama endpoint override (loopback only).
    #[arg(long)]
    pub ollama_endpoint: Option<String>,
    /// Optional custom base URL for openai-compatible or anthropic-compatible providers.
    #[arg(long)]
    pub base_url: Option<String>,
    /// Optional AWS region override.
    #[arg(long)]
    pub region: Option<String>,
    /// Optional reasoning effort (`auto | none | low | medium | high`).
    #[arg(long, value_enum)]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    /// Optional architecture diagram image attachment (validated; unsupported for read-only Q&A).
    #[arg(long)]
    pub image: Option<PathBuf>,
    /// Optional maximum output token budget (`512..=16384`).
    #[arg(long, value_parser = clap::value_parser!(u32).range(512..=16384))]
    pub max_output_tokens: Option<u32>,
    /// Optional cooperative deadline in milliseconds.
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

fn split_ask_target_and_question(
    args: &AskArgs,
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
        InputTarget::File(std::path::Path::new(first))
    };
    Ok((target, args.second.clone()))
}

fn resolve_ask_question(
    inline: Option<String>,
    prompt_file: Option<&std::path::Path>,
) -> Result<String, CliFailure> {
    let raw = match (inline, prompt_file) {
        (Some(_), Some(_)) => {
            return Err(CliFailure::runtime(
                "cannot supply both inline <QUESTION> and --prompt-file",
            ));
        }
        (None, None) => {
            return Err(CliFailure::runtime(
                "either <QUESTION> or --prompt-file <PATH> is required",
            ));
        }
        (Some(q), None) => q,
        (None, Some(path)) if path == Path::new("-") => {
            let bytes = read_bounded_stdin_bytes(MAX_ASK_PROMPT_BYTES, "question")?;
            String::from_utf8(bytes).map_err(|_| {
                CliFailure::validation("ask question from stdin must be valid UTF-8")
            })?
        }
        (None, Some(path)) => read_safe_prompt_file(path)?,
    };
    if raw.trim().is_empty() {
        return Err(CliFailure::validation("ask question must not be empty"));
    }
    if raw.len() > MAX_ASK_PROMPT_BYTES {
        return Err(CliFailure::validation(format!(
            "ask question exceeds maximum {MAX_ASK_PROMPT_BYTES} bytes"
        )));
    }
    Ok(raw)
}

pub(super) fn build_ask_request(
    doc: &ArchitectureDocument,
    args: &AskArgs,
    question: String,
    resolved: &ResolvedAiProvider,
    now: u64,
) -> AskArchitectureRequest {
    let selected_nodes: Vec<String> = args
        .select
        .as_deref()
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    AskArchitectureRequest {
        document_id: doc.meta.id.clone(),
        page_id: args.page.clone(),
        question,
        selected_nodes,
        selected_containers: Vec::new(),
        request_id: format!("cli-ask-{now}"),
        actor: ApprovalActor::CliUser,
        model_profile_id: args.profile.clone(),
        provider: Some(resolved.provider.provider_id().to_string()),
        model: resolved.effective_model.clone(),
        max_output_tokens: args
            .max_output_tokens
            .or(resolved.max_output_tokens)
            .unwrap_or(2048)
            .clamp(512, 16_384),
        max_context_bytes: MAX_ASK_CONTEXT_BYTES,
    }
}

pub fn run_ask(
    args: AskArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.profile.is_some() && args.provider.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --profile with --provider override; use --profile or --provider",
        ));
    }

    let (target, inline_q) = split_ask_target_and_question(&args)?;
    if matches!(target, InputTarget::Stdin) && args.prompt_file.as_deref() == Some(Path::new("-")) {
        return Err(CliFailure::usage(
            "cannot read both document target '-' and --prompt-file '-' from stdin",
        ));
    }
    if let Some(img_path) = args.image.as_deref() {
        let _ = load_cli_image_attachment(img_path)?;
        return Err(CliFailure::runtime(
            "UNSUPPORTED: ask read-only Q&A does not yet attach image bytes to the AI provider",
        )
        .with_hint(
            "Use `prompt2aws generate --image <PATH>` or `prompt2aws edit --image <PATH>` for multimodal topology synthesis",
        ));
    }
    let question = resolve_ask_question(inline_q, args.prompt_file.as_deref())?;
    let doc = load_document_with_global(target, global)?;

    let ro = composition::build_read_only_runtime(global)?;
    let resolved = resolve_provider_opts(
        &ro,
        CliProviderResolveRequest {
            profile: args.profile.clone(),
            provider: args.provider,
            model: args.model.clone(),
            ollama_endpoint: args.ollama_endpoint.clone(),
            base_url: args.base_url.clone(),
            region: args.region.clone(),
        },
    )?;

    let now = unix_now_secs();
    let req = build_ask_request(&doc, &args, question, &resolved, now);

    let progress = StderrProgressSink::new(ro.is_quiet());
    let (resp, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let ro_ref = &ro;
        let provider = resolved.provider.as_ref();
        let doc_ref = &doc;
        let req_ref = &req;
        let progress_ref = &progress;
        async move {
            let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
            ro_ref
                .read_services()
                .ask_architecture_question_with_progress(
                    provider,
                    doc_ref,
                    req_ref,
                    cancel_ref,
                    progress_ref,
                    None,
                )
                .await
        }
    })?;

    if args.json {
        let pretty = serde_json::to_string_pretty(&resp)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else {
        println!("{}", resp.answer_markdown);
    }
    Ok(())
}
