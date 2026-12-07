//! ZIP writer, filename sanitization, and PNG pixel-bound helpers for `export_bundle` (`WLP-4`).

use std::io::{Cursor, Write as _};
use std::sync::Arc;

use axum::http::StatusCode;
use p2a_application::{AppServices, ApplicationError, ExportArchitectureRequest, ExportFormat};
use p2a_ports::{AtomicCancelFlag, CancellationCheck, PortError};
use p2a_schema::layout::ThemePreset;
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use serde::Serialize;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::dto::ApiError;

pub(crate) const MAX_BUNDLE_PAGES: usize = 32;
pub(crate) const MAX_BUNDLE_UNCOMPRESSED_BYTES: usize = 48 * 1024 * 1024;
pub(crate) const MAX_BUNDLE_PNG_PIXELS: u64 = 64_000_000;

#[derive(Serialize)]
struct ManifestPageEntry {
    page_id: String,
    page_name: String,
    filename: String,
    byte_len: usize,
}

pub(crate) fn sanitize_slug(raw: &str, fallback: &str) -> String {
    let mapped: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let collapsed = mapped
        .split('-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let clipped: String = collapsed.chars().take(48).collect();
    if !clipped.is_empty() {
        return clipped;
    }
    let fb: String = fallback
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(48)
        .collect();
    if fb.is_empty() {
        "page".to_string()
    } else {
        fb
    }
}

fn read_png_pixels(bytes: &[u8]) -> Option<u64> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some(u64::from(w).saturating_mul(u64::from(h)))
}

fn limit_err(msg: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "EXPORT_LIMIT_EXCEEDED",
        msg,
        false,
    )
}

fn zip_err(err: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "EXPORT_ZIP_FAILED",
        format!("failed writing ZIP bundle: {err}"),
        false,
    )
}

pub(crate) struct BundleBuildParams {
    pub bundle_fmt: &'static str,
    pub page_fmt: ExportFormat,
    pub ext: &'static str,
    pub theme: ThemePreset,
    pub scale: f32,
    pub strict_aws: bool,
}

pub(crate) fn build_document_zip_bundle(
    services: &AppServices,
    doc: &ArchitectureDocument,
    params: &BundleBuildParams,
    cancel_flag: &Arc<AtomicCancelFlag>,
) -> Result<Vec<u8>, ApiError> {
    if doc.pages.is_empty() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "EXPORT_INVALID_INPUT",
            "document must contain at least one page for bundle export",
            false,
        ));
    }
    if doc.pages.len() > MAX_BUNDLE_PAGES {
        return Err(limit_err(format!(
            "page count {} exceeds bundle limit {}",
            doc.pages.len(),
            MAX_BUNDLE_PAGES
        )));
    }
    let topology_fp =
        fingerprint_topology(doc).map_err(|e| ApiError::from_app(ApplicationError::Schema(e)))?;
    let full_fp =
        fingerprint_full(doc).map_err(|e| ApiError::from_app(ApplicationError::Schema(e)))?;

    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut total_bytes: usize = 0;
    let mut total_pixels: u64 = 0;
    let mut manifest_pages = Vec::with_capacity(doc.pages.len());
    let mut warnings = Vec::new();
    let mut fidelity = ExportFidelity::Lossless;

    for (idx, page) in doc.pages.iter().enumerate() {
        if cancel_flag.is_cancelled() {
            return Err(ApiError::from_app(ApplicationError::Port(
                PortError::cancelled(),
            )));
        }
        let mut export_req = ExportArchitectureRequest {
            format: params.page_fmt,
            page_id: Some(page.id.clone()),
            theme: params.theme,
            png_scale: params.scale,
            ..Default::default()
        };
        export_req.validator_options.strict_aws = params.strict_aws;
        let res = services
            .export_architecture(doc, &export_req, cancel_flag.as_ref())
            .map_err(ApiError::from_app)?;

        total_bytes = total_bytes.saturating_add(res.output.bytes.len());
        if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            return Err(limit_err("bundle uncompressed size exceeds 48 MiB limit"));
        }
        if params.page_fmt == ExportFormat::Png {
            total_pixels =
                total_pixels.saturating_add(read_png_pixels(&res.output.bytes).unwrap_or(0));
            if total_pixels > MAX_BUNDLE_PNG_PIXELS {
                return Err(limit_err("bundle total PNG pixel count exceeds 64M limit"));
            }
        }
        if res.output.fidelity == ExportFidelity::OpaquePreserved {
            fidelity = ExportFidelity::OpaquePreserved;
        }
        warnings.extend(res.output.warnings);
        let filename = format!(
            "page-{:02}-{}.{}",
            idx + 1,
            sanitize_slug(&page.name, &page.id),
            params.ext
        );
        writer.start_file(&filename, opts).map_err(zip_err)?;
        writer.write_all(&res.output.bytes).map_err(zip_err)?;
        manifest_pages.push(ManifestPageEntry {
            page_id: page.id.clone(),
            page_name: page.name.clone(),
            filename,
            byte_len: res.output.bytes.len(),
        });
    }

    let manifest = serde_json::json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topology_fp,
        "full_fingerprint": full_fp,
        "format": params.bundle_fmt,
        "pages": manifest_pages,
        "warnings": warnings,
        "fidelity": fidelity,
        "generated_by": format!("prompt2aws-server/{}", env!("CARGO_PKG_VERSION")),
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(zip_err)?;
    if total_bytes.saturating_add(manifest_bytes.len()) > MAX_BUNDLE_UNCOMPRESSED_BYTES {
        return Err(limit_err("bundle uncompressed size exceeds 48 MiB limit"));
    }
    writer.start_file("manifest.json", opts).map_err(zip_err)?;
    writer.write_all(&manifest_bytes).map_err(zip_err)?;
    writer.finish().map_err(zip_err)?;
    Ok(cursor.into_inner())
}
