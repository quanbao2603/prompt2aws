//! `spec` CLI subcommand: deterministic offline or AI-enhanced Markdown Architecture Specification.

use std::path::PathBuf;

use clap::Args;
use p2a_application::GenerateSpecRequest;
use p2a_ports::CancellationCheck;

use super::long_spec::{resolve_provider_opts, AiProviderArg, CliProviderResolveRequest};
use crate::commands::input::InputTargetArgs;
use crate::commands::output::load_document_with_global;
use crate::commands::output::run_cancellable_async;
use crate::commands::{unix_now_secs, CliFailure, GlobalCliArgs};
use crate::composition_builders::{self, CliOutputWriter, CliReadAccess as _};

#[derive(Debug, Args)]
pub struct SpecArgs {
    #[command(flatten)]
    pub target: InputTargetArgs,
    /// Specific page ID to scope (defaults to all pages).
    #[arg(long)]
    pub page: Option<String>,
    /// Optional AWS region override for pricing and header metadata.
    #[arg(long)]
    pub region: Option<String>,
    /// Omit the Monthly AWS Cost Breakdown (BOM) section.
    #[arg(long)]
    pub no_pricing: bool,
    /// Omit the Well-Architected & Security Review section.
    #[arg(long)]
    pub no_findings: bool,
    /// Enhance the offline Rust baseline specification using an AI provider.
    #[arg(long)]
    pub ai: bool,
    /// Saved model profile ID (requires --ai).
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
    /// Optional cooperative deadline in milliseconds (only with --ai).
    #[arg(long)]
    pub deadline_ms: Option<u64>,
    /// Write Markdown specification to a file path (defaults to stdout).
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Approve overwriting existing --out or writing outside workspace.
    #[arg(long)]
    pub yes: bool,
    /// Emit machine-readable JSON summary (includes full Markdown when no --out is passed).
    #[arg(long)]
    pub json: bool,
}

pub fn run_spec(
    args: SpecArgs,
    global: &GlobalCliArgs,
    tokio_rt: &tokio::runtime::Runtime,
) -> Result<(), CliFailure> {
    if args.profile.is_some() && args.provider.is_some() {
        return Err(CliFailure::runtime(
            "cannot combine --profile with --provider override; use --profile or --provider",
        ));
    }
    if !args.ai
        && (args.profile.is_some()
            || args.provider.is_some()
            || args.model.is_some()
            || args.ollama_endpoint.is_some()
            || args.base_url.is_some())
    {
        return Err(CliFailure::usage(
            "--profile/--provider/--model/--ollama-endpoint/--base-url require --ai",
        ));
    }

    let input_target = args.target.resolve()?;
    let doc = load_document_with_global(input_target, global)?;
    let runtime = composition_builders::build_compute_runtime(global)?;

    let now = unix_now_secs();
    let baseline = runtime
        .read_services()
        .generate_architecture_spec(
            &doc,
            &GenerateSpecRequest {
                page_id: args.page.clone(),
                region: args.region.clone(),
                include_pricing: !args.no_pricing,
                include_findings: !args.no_findings,
                now_epoch_secs: now,
            },
        )
        .map_err(|err| CliFailure::from_application_error(&err))?;

    let final_spec = if args.ai {
        let ro = composition_builders::build_read_only_runtime(global)?;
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
        let request_id = format!("cli-spec-{}_{}", doc.meta.id, now);
        let (enhanced, _, _) = run_cancellable_async(tokio_rt, args.deadline_ms, |cancel| {
            let ro_ref = &ro;
            let provider = resolved.provider.as_ref();
            let eff_model = resolved.effective_model.clone();
            let baseline_ref = &baseline;
            let req_id_ref = &request_id;
            async move {
                let cancel_ref: &dyn CancellationCheck = cancel.as_ref();
                ro_ref
                    .read_services()
                    .enhance_architecture_spec_with_ai(
                        provider,
                        baseline_ref,
                        req_id_ref,
                        eff_model,
                        cancel_ref,
                    )
                    .await
            }
        })?;
        enhanced
    } else {
        baseline
    };

    if let Some(out_path) = args.out.as_deref() {
        let writer: CliOutputWriter = composition_builders::build_output_writer(global)?;
        let approved = writer.prepare_output_file(
            out_path,
            args.yes,
            false,
            "write architecture specification",
        )?;
        writer.write_file_atomic(&approved, final_spec.markdown.as_bytes())?;
    }

    if args.json {
        let payload = serde_json::to_value(&final_spec)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        let pretty = serde_json::to_string_pretty(&payload)
            .map_err(|err| CliFailure::runtime(err.to_string()))?;
        println!("{pretty}");
    } else if args.out.is_none() {
        println!("{}", final_spec.markdown);
    } else if !runtime.is_quiet() {
        println!(
            "SPEC OK: document='{}' mode='{}' pages={} nodes={} edges={} out='{}'",
            final_spec.document_id,
            final_spec.mode,
            final_spec.page_count,
            final_spec.node_count,
            final_spec.edge_count,
            args.out
                .as_deref()
                .map_or("<stdout>", |p| p.to_str().unwrap_or("<path>"))
        );
    }
    Ok(())
}
