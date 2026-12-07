//! Bounded CLI input readers, `InputTarget` (`FILE | - | --doc ID`),
//! symlink/NTFS reparse guards, and bounded secret reader (`CLI-0`).

use std::fs::{self, File};
use std::io::{self, BufRead, IsTerminal as _, Read as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use clap::Args;
use p2a_ai::{MAX_INPUT_BYTES, MAX_INPUT_CHARS};
use p2a_schema::{parse_json, parse_yaml, ArchitectureDocument};

use crate::commands::output::format_schema_error;
use crate::commands::CliFailure;

/// Bounded document file / stdin ceiling (`4 MiB`).
pub const MAX_DOC_INPUT_BYTES: usize = 4 * 1024 * 1024;
/// Bounded single-line secret input from piped stdin (`4 KiB`).
pub const MAX_SECRET_LINE_BYTES: usize = 4 * 1024;

static STDIN_CONSUMED: AtomicBool = AtomicBool::new(false);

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

pub fn mark_stdin_consumed() {
    STDIN_CONSUMED.store(true, Ordering::SeqCst);
}

pub fn is_stdin_consumed() -> bool {
    STDIN_CONSUMED.load(Ordering::SeqCst)
}

/// Returns `true` for POSIX symlinks and Windows symlinks / NTFS reparse points (junctions).
pub fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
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

pub fn current_dir_canonical() -> Result<PathBuf, CliFailure> {
    let cwd = std::env::current_dir()
        .map_err(|err| CliFailure::runtime(format!("failed resolving working directory: {err}")))?;
    fs::canonicalize(&cwd).map_err(|err| {
        CliFailure::runtime(format!("failed canonicalizing working directory: {err}"))
    })
}

/// Resolves `path` relative to `cwd` and verifies that no traversed component or target
/// is a symlink or NTFS reparse point.
pub fn resolve_and_check_no_reparse(path: &Path, cwd: &Path) -> Result<PathBuf, CliFailure> {
    let raw_str = path.to_string_lossy();
    if raw_str.trim().is_empty() || raw_str.chars().any(|c| c.is_control()) {
        return Err(CliFailure::runtime(
            "path must be non-empty and free of control characters",
        ));
    }

    let mut cursor = if path.is_absolute() {
        PathBuf::new()
    } else {
        fs::canonicalize(cwd).map_err(|err| {
            CliFailure::runtime(format!("failed canonicalizing working directory: {err}"))
        })?
    };

    for comp in path.components() {
        match comp {
            Component::Prefix(prefix) => cursor.push(prefix.as_os_str()),
            Component::RootDir => cursor.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(meta) = fs::symlink_metadata(&cursor) {
                    if is_reparse_or_symlink(&meta) {
                        return Err(CliFailure::runtime(format!(
                            "refusing symlink/reparse point at '{}'",
                            cursor.display()
                        )));
                    }
                }
                if !cursor.pop() {
                    return Err(CliFailure::runtime(format!(
                        "invalid parent traversal in path '{}'",
                        path.display()
                    )));
                }
            }
            Component::Normal(seg) => {
                cursor.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&cursor) {
                    if is_reparse_or_symlink(&meta) {
                        return Err(CliFailure::runtime(format!(
                            "refusing symlink/reparse point at '{}'",
                            cursor.display()
                        )));
                    }
                }
            }
        }
    }
    Ok(cursor)
}

/// Reads up to `max_bytes` from a regular non-symlink/non-reparse file (`limit + 1` guard).
pub fn read_bounded_file_bytes(
    path: &Path,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>, CliFailure> {
    let cwd = current_dir_canonical()?;
    let resolved = resolve_and_check_no_reparse(path, &cwd)?;
    let link_meta = fs::symlink_metadata(&resolved).map_err(|err| {
        CliFailure::runtime(format!("cannot access {label} '{}': {err}", path.display()))
    })?;
    if is_reparse_or_symlink(&link_meta) || !link_meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' must be a regular non-symlink file",
            path.display()
        )));
    }
    let file = File::open(&resolved).map_err(|err| {
        CliFailure::runtime(format!(
            "failed opening {label} '{}': {err}",
            path.display()
        ))
    })?;
    let handle_meta = file.metadata().map_err(|err| {
        CliFailure::runtime(format!(
            "failed inspecting {label} '{}': {err}",
            path.display()
        ))
    })?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' handle is not a regular file",
            path.display()
        )));
    }
    if handle_meta.len() > max_bytes as u64 {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' exceeds {max_bytes} byte limit ({} > {max_bytes})",
            path.display(),
            handle_meta.len()
        )));
    }
    let mut buf = Vec::new();
    file.take((max_bytes + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| {
            CliFailure::runtime(format!(
                "failed reading {label} '{}': {err}",
                path.display()
            ))
        })?;
    if buf.len() > max_bytes {
        return Err(CliFailure::runtime(format!(
            "{label} '{}' exceeds {max_bytes} byte limit",
            path.display()
        )));
    }
    Ok(buf)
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

/// Workspace-relative `.md`/`.txt` reader enforcing `long_spec_cli_tests.rs` path invariants.
pub fn read_safe_prompt_file(path: &Path) -> Result<String, CliFailure> {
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

    let cwd = current_dir_canonical()?;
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
    let handle_meta = file
        .metadata()
        .map_err(|err| CliFailure::validation(format!("failed inspecting --prompt-file: {err}")))?;
    if is_reparse_or_symlink(&handle_meta) || !handle_meta.is_file() {
        return Err(CliFailure::validation(
            "--prompt-file handle is not a regular file",
        ));
    }
    let mut buf = Vec::new();
    file.take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|err| CliFailure::validation(format!("failed reading --prompt-file: {err}")))?;
    if buf.len() > MAX_INPUT_BYTES {
        return Err(CliFailure::validation(format!(
            "--prompt-file exceeds {MAX_INPUT_BYTES} byte limit"
        )));
    }
    let text = String::from_utf8(buf)
        .map_err(|_| CliFailure::validation("--prompt-file must be valid UTF-8"))?;
    if text.chars().count() > MAX_INPUT_CHARS {
        return Err(CliFailure::validation(format!(
            "--prompt-file exceeds {MAX_INPUT_CHARS} character limit"
        )));
    }
    Ok(text)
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
