//! `--prompt-file`, `--spec-mode`, Ctrl-C/deadline cancellation, and long-spec JSON report
//! helpers for `prompt2aws generate` (`Wave B7-3`).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use clap::ValueEnum;
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, ApplicationError, LongSpecMode,
};
use p2a_ports::AtomicCancelFlag;

use crate::commands::input::read_safe_prompt_file;
use crate::commands::CliFailure;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum SpecModeArg {
    #[default]
    Auto,
    Standard,
    SinglePage,
    MultiPage,
}

impl SpecModeArg {
    pub fn into_mode(self) -> LongSpecMode {
        match self {
            Self::Auto => LongSpecMode::Auto,
            Self::Standard => LongSpecMode::Standard,
            Self::SinglePage => LongSpecMode::SinglePage,
            Self::MultiPage => LongSpecMode::MultiPage,
        }
    }
}

pub(super) struct ResolvedCliPrompt {
    pub text: String,
    pub source_digest: String,
}

pub(super) fn resolve_cli_prompt(
    inline: Option<String>,
    prompt_file: Option<&Path>,
) -> Result<ResolvedCliPrompt, CliFailure> {
    match (inline, prompt_file) {
        (Some(_), Some(_)) => Err(CliFailure::validation(
            "cannot supply both inline <PROMPT> and --prompt-file; pass only one",
        )),
        (None, None) => Err(CliFailure::validation(
            "either <PROMPT> or --prompt-file <PATH> is required",
        )),
        (Some(text), None) => {
            enforce_prompt_limits(&text)?;
            let digest = summarize_prompt_for_chat(&text).prompt_source_digest;
            Ok(ResolvedCliPrompt {
                text,
                source_digest: digest,
            })
        }
        (None, Some(path)) => {
            let text = read_safe_prompt_file(path)?;
            enforce_prompt_limits(&text)?;
            let digest = summarize_prompt_for_chat(&text).prompt_source_digest;
            Ok(ResolvedCliPrompt {
                text,
                source_digest: digest,
            })
        }
    }
}

fn enforce_prompt_limits(text: &str) -> Result<(), CliFailure> {
    if text.trim().is_empty() {
        return Err(CliFailure::validation("prompt must not be empty"));
    }
    if text.len() > MAX_INPUT_BYTES {
        return Err(CliFailure::validation(format!(
            "prompt exceeds maximum {MAX_INPUT_BYTES} bytes"
        )));
    }
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err(CliFailure::validation(format!(
            "prompt exceeds maximum {MAX_INPUT_CHARS} characters"
        )));
    }
    Ok(())
}

pub(super) fn run_with_deadline_cancel<F, Fut>(
    tokio_rt: &tokio::runtime::Runtime,
    deadline_ms: Option<u64>,
    make_fut: F,
) -> Result<AiProposalPreview, CliFailure>
where
    F: FnOnce(Arc<AtomicCancelFlag>) -> Fut,
    Fut: std::future::Future<Output = Result<AiProposalPreview, ApplicationError>>,
{
    let cancel = Arc::new(AtomicCancelFlag::new());
    tokio_rt.block_on(async {
        let timer_task = deadline_ms.map(|ms| {
            let cancel_tmr = Arc::clone(&cancel);
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(ms.max(1))).await;
                cancel_tmr.cancel();
            })
        });
        let res = make_fut(Arc::clone(&cancel)).await;
        if let Some(t) = timer_task {
            t.abort();
        }
        res.map_err(|err| CliFailure::from_application_error(&err))
    })
}

pub(super) fn attach_long_spec_report_fields(
    report: &mut serde_json::Value,
    preview: &AiProposalPreview,
    source_digest: Option<&str>,
) {
    if let Some(digest) = preview
        .long_spec_provenance
        .as_ref()
        .map(|p| p.source_digest.as_str())
        .or(source_digest)
    {
        report["source_digest"] = serde_json::json!(digest);
    }
    if let Some(ref bp) = preview.blueprint {
        report["blueprint"] = serde_json::json!(bp);
    }
    if let Some(ref cov) = preview.coverage_report {
        report["coverage_report"] = serde_json::json!(cov);
    }
    if let Some(ref lsp) = preview.long_spec_provenance {
        report["long_spec_provenance"] = serde_json::json!(lsp);
    }
    if !preview.page_layouts.is_empty() {
        report["page_layouts_count"] = serde_json::json!(preview.page_layouts.len());
    }
}
