//! Local multimodal image validation and base64 encoding for CLI Vision commands.

use std::fs;
use std::path::Path;

use base64::Engine as _;
use p2a_ports::AiImageAttachment;

use crate::commands::CliFailure;

/// Strict 4 MiB raw image limit before base64 encoding (`SPEC.md` §1.3).
pub const MAX_CLI_IMAGE_BYTES: u64 = 4 * 1024 * 1024;

/// Loads, validates (existence, `<= 4 MiB`, extension + magic bytes), and base64-encodes
/// an image attachment for `SemanticHealConfig::image_attachments`.
pub(crate) fn load_cli_image_attachment(path: &Path) -> Result<AiImageAttachment, CliFailure> {
    let meta = fs::metadata(path).map_err(|err| {
        CliFailure::validation(format!(
            "cannot access image file '{}': {err}",
            path.display()
        ))
    })?;
    if !meta.is_file() {
        return Err(CliFailure::validation(format!(
            "image path '{}' is not a regular file",
            path.display()
        )));
    }
    if meta.len() == 0 {
        return Err(CliFailure::validation(format!(
            "image file '{}' is empty",
            path.display()
        )));
    }
    if meta.len() > MAX_CLI_IMAGE_BYTES {
        return Err(CliFailure::validation(format!(
            "image file '{}' exceeds 4 MiB limit ({} > {} bytes)",
            path.display(),
            meta.len(),
            MAX_CLI_IMAGE_BYTES
        )));
    }

    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let expected_mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => {
            return Err(CliFailure::validation(format!(
                "unsupported image extension for '{}'; expected .png, .jpg, .jpeg, or .webp",
                path.display()
            )));
        }
    };

    let bytes = fs::read(path).map_err(|err| {
        CliFailure::validation(format!(
            "failed reading image file '{}': {err}",
            path.display()
        ))
    })?;
    if bytes.is_empty() || (bytes.len() as u64) > MAX_CLI_IMAGE_BYTES {
        return Err(CliFailure::validation(format!(
            "image file '{}' size {} bytes is outside allowed 1..={} byte range",
            path.display(),
            bytes.len(),
            MAX_CLI_IMAGE_BYTES
        )));
    }

    if !matches_magic_bytes(expected_mime, &bytes) {
        return Err(CliFailure::validation(format!(
            "image file '{}' content does not match expected {expected_mime} magic bytes",
            path.display()
        )));
    }

    let base64_data = base64::engine::general_purpose::STANDARD.encode(&bytes);
    AiImageAttachment {
        mime_type: expected_mime.to_string(),
        base64_data,
    }
    .normalized()
    .map_err(|err| CliFailure::validation(err.message))
}

fn matches_magic_bytes(mime_type: &str, bytes: &[u8]) -> bool {
    match mime_type {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        _ => false,
    }
}
