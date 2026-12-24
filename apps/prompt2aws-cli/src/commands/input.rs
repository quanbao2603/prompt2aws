//! Bounded CLI input readers, `InputTarget` (`FILE | - | --doc ID`),
//! symlink/NTFS reparse guards, and bounded secret reader (`CLI-0`).

use std::io::{self, BufRead, IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use clap::Args;
use p2a_schema::{parse_json, parse_yaml, ArchitectureDocument, SchemaError};

pub use crate::cli_types::{is_stdin_consumed, mark_stdin_consumed, CliFailure};
pub use crate::fs_guard::{
    current_dir_canonical, is_reparse_or_symlink, read_bounded_file_bytes, read_safe_prompt_file,
    resolve_and_check_no_reparse, scan_p2a_raw_directory,
};

/// Bounded document file / stdin ceiling (`4 MiB`).
pub const MAX_DOC_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Bounded single-line secret input from piped stdin (`4 KiB`).
pub const MAX_SECRET_LINE_BYTES: usize = 4 * 1024;

pub fn format_schema_error(err: SchemaError) -> String {
    match err {
        SchemaError::ValidationFailed { report } => {
            let mut lines = vec![format!(
                "validation failed with {} error(s):",
                report.errors().count()
            )];
            for issue in &report.issues {
                lines.push(format!(
                    "  [{:?}] {} @ {}: {}",
                    issue.severity, issue.code, issue.path, issue.message
                ));
            }
            lines.join("\n")
        }
        other => other.to_string(),
    }
}

/// Shared CLI input selector (`FILE | - | --doc ID`).
#[derive(Debug, Clone, Args)]
pub struct InputTargetArgs {
    /// Path to `.p2a.yaml` / `.p2a.json` document, or `-` for bounded stdin (<= 4 MiB).
    #[arg(
        value_name = "FILE",
        required_unless_present = "doc",
        conflicts_with = "doc"
    )]
    pub file: Option<PathBuf>,
    /// Document ID in the local workspace SQLite database.
    #[arg(long, value_name = "ID", conflicts_with = "file")]
    pub doc: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum InputTarget<'a> {
    File(&'a Path),
    Stdin,
    Doc(&'a str),
}

/// Shared CLI selector supporting single file / stdin / `--doc` OR bounded directory `--dir` (`C2-3`).
#[derive(Debug, Clone, Args)]
pub struct BatchInputTargetArgs {
    /// Path to `.p2a.yaml` / `.p2a.json` document, or `-` for bounded stdin (<= 4 MiB).
    #[arg(
        value_name = "FILE",
        required_unless_present_any = ["doc", "dir"],
        conflicts_with_all = ["doc", "dir"]
    )]
    pub file: Option<PathBuf>,
    /// Document ID in the local workspace SQLite database.
    #[arg(long, value_name = "ID", conflicts_with_all = ["file", "dir"])]
    pub doc: Option<String>,
    /// Bounded directory scan for `.p2a.yaml` / `.p2a.yml` / `.p2a.json` documents (<= 200 files, depth <= 8).
    #[arg(long, value_name = "DIR", conflicts_with_all = ["file", "doc"])]
    pub dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy)]
pub enum BatchInputTarget<'a> {
    Single(InputTarget<'a>),
    Dir(&'a Path),
}

impl BatchInputTargetArgs {
    pub fn resolve(&self) -> Result<BatchInputTarget<'_>, CliFailure> {
        if let Some(dir) = self.dir.as_deref() {
            if self.file.is_some() || self.doc.is_some() {
                return Err(CliFailure::runtime(
                    "cannot combine --dir with positional <FILE> or --doc <ID>",
                ));
            }
            if dir.to_string_lossy().trim().is_empty() {
                return Err(CliFailure::runtime("--dir <DIR> must not be empty"));
            }
            return Ok(BatchInputTarget::Dir(dir));
        }
        resolve_input_target(self.file.as_deref(), self.doc.as_deref())
            .map(BatchInputTarget::Single)
    }
}

impl InputTargetArgs {
    pub fn resolve(&self) -> Result<InputTarget<'_>, CliFailure> {
        resolve_input_target(self.file.as_deref(), self.doc.as_deref())
    }
}

pub fn resolve_input_target<'a>(
    file: Option<&'a Path>,
    doc: Option<&'a str>,
) -> Result<InputTarget<'a>, CliFailure> {
    match (file, doc) {
        (Some(_), Some(_)) => Err(CliFailure::runtime(
            "cannot combine positional <FILE> and --doc <ID>; pass only one input source",
        )),
        (None, None) => Err(CliFailure::runtime(
            "an input source (<FILE>, '-', or --doc <ID>) is required",
        )),
        (Some(path), None) => {
            if path == Path::new("-") {
                Ok(InputTarget::Stdin)
            } else {
                Ok(InputTarget::File(path))
            }
        }
        (None, Some(id)) => {
            let trimmed = id.trim();
            if trimmed.is_empty() {
                return Err(CliFailure::runtime("--doc <ID> must not be empty"));
            }
            Ok(InputTarget::Doc(trimmed))
        }
    }
}

/// Reads up to `max_bytes` from stdin (`limit + 1` guard) and marks stdin consumed.
pub fn read_bounded_stdin_bytes(max_bytes: usize, label: &str) -> Result<Vec<u8>, CliFailure> {
    if is_stdin_consumed() {
        return Err(CliFailure::runtime(
            "stdin was already consumed and cannot be read again",
        ));
    }
    mark_stdin_consumed();
    let mut buf = Vec::new();
    io::stdin()
        .lock()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| CliFailure::runtime(format!("failed reading {label} from stdin: {err}")))?;
    if buf.len() > max_bytes {
        return Err(CliFailure::runtime(format!(
            "{label} from stdin exceeds {max_bytes} byte limit"
        )));
    }
    Ok(buf)
}

pub fn parse_document_bytes(
    bytes: &[u8],
    path_hint: Option<&Path>,
) -> Result<ArchitectureDocument, CliFailure> {
    let raw = std::str::from_utf8(bytes)
        .map_err(|_| CliFailure::validation("document input must be valid UTF-8"))?;
    let is_json = match path_hint {
        Some(p) => p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json")),
        None => raw.trim_start().starts_with('{'),
    };
    let parsed = if is_json {
        parse_json(raw)
    } else {
        parse_yaml(raw)
    };
    parsed.map_err(|err| CliFailure::validation(format_schema_error(err)))
}

pub fn load_document_from_path(path: &Path) -> Result<ArchitectureDocument, CliFailure> {
    if path == Path::new("-") {
        let bytes = read_bounded_stdin_bytes(MAX_DOC_INPUT_BYTES, "document")?;
        return parse_document_bytes(&bytes, None);
    }
    let bytes = read_bounded_file_bytes(path, MAX_DOC_INPUT_BYTES, "document")?;
    parse_document_bytes(&bytes, Some(path))
}

pub fn load_document_from_target(
    target: InputTarget<'_>,
) -> Result<ArchitectureDocument, CliFailure> {
    match target {
        InputTarget::File(path) => load_document_from_path(path),
        InputTarget::Stdin => {
            let bytes = read_bounded_stdin_bytes(MAX_DOC_INPUT_BYTES, "document")?;
            parse_document_bytes(&bytes, None)
        }
        InputTarget::Doc(id) => Err(CliFailure::runtime(format!(
            "--doc '{id}' selector is not wired yet in CLI-0; pass a file path or '-' for stdin"
        ))),
    }
}

/// Reads a secret from TTY (`rpassword`) or a single bounded line (`<= 4 KiB`) from stdin.
pub fn read_bounded_secret(prompt: &str) -> Result<String, CliFailure> {
    if io::stdin().is_terminal() {
        let secret = rpassword::prompt_password(prompt).map_err(|err| {
            CliFailure::runtime(format!(
                "failed reading masked credential from terminal: {err}"
            ))
        })?;
        if secret.len() > MAX_SECRET_LINE_BYTES {
            return Err(CliFailure::runtime(format!(
                "credential exceeds {MAX_SECRET_LINE_BYTES} byte limit"
            )));
        }
        return Ok(secret);
    }
    if is_stdin_consumed() {
        return Err(CliFailure::runtime(
            "stdin was already consumed and cannot be used for secret input",
        ));
    }
    mark_stdin_consumed();
    let mut stdin_lock = io::stdin().lock();
    read_bounded_secret_from_reader(&mut stdin_lock).map_err(CliFailure::runtime)
}

pub fn read_bounded_secret_from_reader<R: BufRead>(reader: &mut R) -> Result<String, String> {
    let mut buf = Vec::new();
    reader
        .take((MAX_SECRET_LINE_BYTES + 1) as u64)
        .read_until(b'\n', &mut buf)
        .map_err(|err| format!("failed reading credential from stdin: {err}"))?;
    if buf.len() > MAX_SECRET_LINE_BYTES {
        return Err(format!(
            "credential line exceeds {MAX_SECRET_LINE_BYTES} byte limit"
        ));
    }
    String::from_utf8(buf).map_err(|_| "credential input must be valid UTF-8".to_string())
}
