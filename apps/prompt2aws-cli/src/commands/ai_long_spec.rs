//! `--prompt-file`, `--spec-mode`, Ctrl-C/deadline cancellation, and long-spec JSON report
//! helpers for `prompt2aws generate` (`Wave B7-3`).

use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::Duration;

use clap::ValueEnum;
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_application::{
    summarize_prompt_for_chat, AiProposalPreview, ApplicationError, LongSpecMode,
};
use p2a_ports::AtomicCancelFlag;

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

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink()
            || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

fn read_safe_prompt_file(path: &Path) -> Result<String, CliFailure> {
    let raw_str = path.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.chars().any(|c| c.is_control()) {
        return Err(CliFailure::validation(
            "--prompt-file path must be non-empty and free of control characters",
        ));
    }
    if path.is_absolute() || raw_str.starts_with('\\') || raw_str.starts_with('/') {
        return Err(CliFailure::validation(
            "--prompt-file must be a workspace-relative path",
        ));
    }
    for comp in path.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                return Err(CliFailure::validation(
                    "--prompt-file must be a workspace-relative path",
                ));
            }
            Component::ParentDir => {
                return Err(CliFailure::validation(format!(
                    "path traversal ('..') rejected in --prompt-file '{}'",
                    path.display()
                )));
            }
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str() {
                    if s.starts_with('.') {
                        return Err(CliFailure::validation(format!(
                            "hidden file/directory '{s}' rejected in --prompt-file"
                        )));
                    }
                }
            }
            Component::CurDir => {}
        }
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "md" | "txt") {
        return Err(CliFailure::validation(format!(
            "unsupported --prompt-file extension '.{ext}'; only .md and .txt are allowed"
        )));
    }

    // Unconditionally walk every Normal segment from cwd and block symlinks / NTFS reparse points.
    let cwd = std::env::current_dir()
        .and_then(fs::canonicalize)
        .map_err(|e| CliFailure::runtime(format!("failed resolving working directory: {e}")))?;
    let mut cursor = cwd.clone();
    for comp in path.components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            let seg_meta = fs::symlink_metadata(&cursor).map_err(|err| {
                CliFailure::validation(format!(
                    "cannot access --prompt-file '{}': {err}",
                    path.display()
                ))
            })?;
            if is_reparse_or_symlink(&seg_meta) {
                return Err(CliFailure::validation(format!(
                    "symlink/junction escape rejected at '{}'",
                    cursor.display()
                )));
            }
        }
    }

    let meta = fs::symlink_metadata(&cursor).map_err(|err| {
        CliFailure::validation(format!(
            "cannot access --prompt-file '{}': {err}",
            path.display()
        ))
    })?;
    if is_reparse_or_symlink(&meta) || !meta.is_file() {
        return Err(CliFailure::validation(format!(
            "--prompt-file '{}' must be a regular non-symlink file",
            path.display()
        )));
    }
    let canon = fs::canonicalize(&cursor).map_err(|err| {
        CliFailure::validation(format!("failed canonicalizing --prompt-file: {err}"))
    })?;
    if !canon.starts_with(&cwd) {
        return Err(CliFailure::validation(
            "--prompt-file escapes working directory",
        ));
    }
    if meta.len() > MAX_INPUT_BYTES as u64 {
        return Err(CliFailure::validation(format!(
            "--prompt-file '{}' exceeds {MAX_INPUT_BYTES} byte limit",
            path.display()
        )));
    }

    let file = File::open(&canon)
        .map_err(|err| CliFailure::validation(format!("failed opening --prompt-file: {err}")))?;
    let mut buf = Vec::new();
    file.take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| CliFailure::validation(format!("failed reading --prompt-file: {err}")))?;
    if buf.len() > MAX_INPUT_BYTES {
        return Err(CliFailure::validation(format!(
            "--prompt-file exceeds {MAX_INPUT_BYTES} byte limit"
        )));
    }
    String::from_utf8(buf).map_err(|_| CliFailure::validation("--prompt-file must be valid UTF-8"))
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
        res.map_err(|err| CliFailure::runtime(err.to_string()))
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
