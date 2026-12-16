//! `distill` read-only specification distillation CLI subcommand (`Wave U8`, `C1-2`).
//!
//! Condenses raw Vietnamese/English specifications into a concise 6-section Markdown
//! Architecture Brief without creating or mutating `.prompt2aws/` SQLite state.

use std::path::PathBuf;

use clap::Args;
use p2a_ai::DISTILL_DEFAULT_MAX_OUTPUT_TOKENS;
use p2a_application::DistillSpecRequest;
use p2a_ports::{ApprovalActor, CancellationCheck};

use crate::commands::ai::AiProviderArg;
use crate::commands::ai_long_spec::{
    resolve_cli_prompt, resolve_provider_opts, CliProviderResolveRequest,
};
use crate::commands::models::ReasoningEffortArg;
use crate::commands::progress::{run_cancellable_async, StderrProgressSink};
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition::{self, CliReadAccess as _};

#[derive(Debug, Args)]
pub struct DistillArgs {
    /// Raw architecture specification text (secrets are redacted before outbound calls).
    pub prompt: Option<String>,
    /// Read raw specification from a workspace-relative .md/.txt file, or '-' for bounded stdin.
    #[arg(long)]
    pub prompt_file: Option<PathBuf>,
    /// Saved model profile ID from workspace SQLite / keyring.
    #[arg(long)]
    pub profile: Option<String>,
    /// AI provider adapter to invoke (defaults to `mock` when `--profile` is omitted).
    #[arg(long, value_enum)]
    pub provider: Option<AiProviderArg>,
    /// Optional provider model override.
    #[arg(long)]
    pub model: Option<String>,
    /// Optional custom base URL for openai-compatible or anthropic-compatible providers.
    #[arg(long)]
    pub base_url: Option<String>,
    /// Optional local Ollama endpoint override (loopback only).
    #[arg(long)]
    pub ollama_endpoint: Option<String>,
    /// Optional AWS region override.
    #[arg(long)]
    pub region: Option<String>,
    /// Optional reasoning effort (`auto | none | low | medium | high`).
    #[arg(long, value_enum)]
    pub reasoning_effort: Option<ReasoningEffortArg>,
    /// Optional maximum output token budget (`512..=65536`).
    #[arg(long, value_parser = clap::value_parser!(u32).range(512..=65536))]
    pub max_output_tokens: Option<u32>,
    /// Optional output path to write the distilled Markdown brief atomically.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Approve overwriting an existing `--out` file or writing outside the workspace.
    #[arg(long)]
    pub yes: bool,
    /// Optional cooperative deadline in milliseconds (`exit 130` on timeout).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Emit machine-readable JSON metadata + brief to stdout (not valid Markdown pipe input).
    #[arg(long)]
    pub json: bool,
}

pub fn run_distill(
    args: DistillArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    let runtime = composition::build_read_only_runtime(global)?;
    let output_writer = args
        .out
        .as_deref()
        .map(|_| composition::build_output_writer(global))
        .transpose()?;
    let approved_out = match (output_writer.as_ref(), args.out.as_deref()) {
        (Some(w), Some(path)) => {
            Some(w.prepare_output_file(path, args.yes, false, "write distilled specification")?)
        }
        _ => None,
    };

    let resolved_prompt = resolve_cli_prompt(args.prompt, args.prompt_file.as_deref())?;
    let resolved = resolve_provider_opts(
        &runtime,
        CliProviderResolveRequest {
            profile: args.profile,
            provider: args.provider,
            model: args.model,
            ollama_endpoint: args.ollama_endpoint,
            base_url: args.base_url,
            region: args.region,
        },
    )?;

    let now = unix_now_secs();
    let req = DistillSpecRequest {
        prompt: resolved_prompt.text,
        request_id: format!("cli-distill-{now}"),
        actor: ApprovalActor::CliUser,
        model_profile_id: None,
        provider: None,
        model: resolved.effective_model,
        max_output_tokens: args
            .max_output_tokens
            .or(resolved.max_output_tokens)
            .unwrap_or(DISTILL_DEFAULT_MAX_OUTPUT_TOKENS),
    };

    let progress = StderrProgressSink::new(runtime.is_quiet());
    let (resp, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
        let rt_ref = &runtime;
        let provider = resolved.provider.as_ref();
        let req_ref = &req;
        let progress_ref = &progress;
        async move {
            let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
            rt_ref
                .read_services()
                .distill_spec_with_progress(provider, req_ref, cancel_ref, progress_ref)
                .await
        }
    })?;

    if let (Some(w), Some(target)) = (output_writer.as_ref(), approved_out.as_deref()) {
        let mut content = resp.brief_markdown.clone();
        if !content.ends_with('\n') {
            content.push('\n');
        }
        w.write_file_atomic(target, content.as_bytes())?;
    }

    if args.json {
        let pretty = serde_json::to_string_pretty(&resp)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if approved_out.is_none() {
        if resp.brief_markdown.ends_with('\n') {
            print!("{}", resp.brief_markdown);
        } else {
            println!("{}", resp.brief_markdown);
        }
    }
    Ok(())
}
