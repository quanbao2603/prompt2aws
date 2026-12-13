//! Multi-page ZIP bundles (`svg-zip`, `png-zip`) and atomic `--all-pages --out-dir` export (`CLI-4`).

use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};
use std::path::Path;

use p2a_application::{ApplicationError, ExportArchitectureRequest, ExportFormat};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::{fingerprint_full, fingerprint_topology, ArchitectureDocument};
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::commands::CliFailure;
use crate::composition::CliRuntime;

pub const MAX_BUNDLE_PAGES: usize = 32;
pub const MAX_BUNDLE_UNCOMPRESSED_BYTES: usize = 48 * 1024 * 1024;
pub const MAX_BUNDLE_PNG_PIXELS: u64 = 64_000_000;

#[derive(Debug, Clone, Copy)]
pub struct MultiPageBundleParams {
    pub bundle_format: &'static str,
    pub page_format: ExportFormat,
    pub ext: &'static str,
    pub theme: ThemePreset,
    pub edge_routing: EdgeRoutingStyle,
    pub explicit_scale: Option<f32>,
    pub scale: f32,
    pub strict_aws: bool,
}

#[derive(Debug)]
pub struct BundleManifestPage {
    pub page_id: String,
    pub page_name: String,
    pub filename: String,
    pub byte_len: usize,
}

impl BundleManifestPage {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "page_id": self.page_id,
            "page_name": self.page_name,
            "filename": self.filename,
            "byte_len": self.byte_len,
        })
    }
}

#[derive(Debug)]
pub struct BuiltMultiPageFiles {
    pub files: BTreeMap<String, Vec<u8>>,
    pub page_count: usize,
    pub total_bytes: usize,
    pub fidelity: ExportFidelity,
    pub warnings: Vec<String>,
}

pub fn sanitize_page_slug(raw: &str, fallback: &str) -> String {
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

fn validate_png_raster_budget(
    width: f64,
    height: f64,
    scale: f32,
    running_pixels: u64,
) -> Result<(), CliFailure> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Ok(());
    }
    let s = f64::from(scale.max(1.0));
    let px_w = (width * s).ceil().max(1.0) as u64;
    let px_h = (height * s).ceil().max(1.0) as u64;
    let page_pixels = px_w.saturating_mul(px_h);
    if running_pixels.saturating_add(page_pixels) > MAX_BUNDLE_PNG_PIXELS {
        return Err(CliFailure::runtime(format!(
            "EXPORT_LIMIT_EXCEEDED: projected bundle PNG pixel count exceeds {MAX_BUNDLE_PNG_PIXELS} pixel limit"
        )));
    }
    Ok(())
}

fn build_multipage_files(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
) -> Result<BuiltMultiPageFiles, CliFailure> {
    if doc.pages.is_empty() {
        return Err(CliFailure::validation(
            "document must contain at least one page for multi-page export",
        ));
    }
    if doc.pages.len() > MAX_BUNDLE_PAGES {
        return Err(CliFailure::runtime(format!(
            "EXPORT_LIMIT_EXCEEDED: page count {} exceeds bundle limit {}",
            doc.pages.len(),
            MAX_BUNDLE_PAGES
        )));
    }

    let topology_fp = fingerprint_topology(doc)
        .map_err(|err| CliFailure::from_application_error(&ApplicationError::Schema(err)))?;
    let full_fp = fingerprint_full(doc)
        .map_err(|err| CliFailure::from_application_error(&ApplicationError::Schema(err)))?;

    let mut files = BTreeMap::new();
    let mut manifest_pages = Vec::with_capacity(doc.pages.len());
    let mut total_bytes: usize = 0;
    let mut total_pixels: u64 = 0;
    let mut warnings = Vec::new();
    let mut warning_lines = Vec::new();
    let mut fidelity = ExportFidelity::Lossless;

    for (idx, page) in doc.pages.iter().enumerate() {
        if params.page_format == ExportFormat::Png {
            let mut layout_req = p2a_application::RenderArchitectureRequest {
                page_id: Some(page.id.clone()),
                ..Default::default()
            };
            layout_req.validator_options.strict_aws = params.strict_aws;
            layout_req.validator_options.include_best_practices = true;
            let pre_layout = runtime
                .services
                .render_architecture(doc, &layout_req, &NeverCancelled)
                .map_err(|err| CliFailure::from_application_error(&err))?;
            if let Some(layout) = pre_layout.layouts.first() {
                validate_png_raster_budget(
                    f64::from(layout.bounds.w),
                    f64::from(layout.bounds.h),
                    params.scale,
                    total_pixels,
                )?;
            }
        }

        let mut req = ExportArchitectureRequest {
            format: params.page_format,
            page_id: Some(page.id.clone()),
            theme: params.theme,
            edge_routing: params.edge_routing,
            png_scale: params.scale,
            ..Default::default()
        };
        req.validator_options.strict_aws = params.strict_aws;
        req.validator_options.include_best_practices = true;

        let res = runtime
            .services
            .export_architecture_with_scale(doc, &req, params.explicit_scale, &NeverCancelled)
            .map_err(|err| CliFailure::from_application_error(&err))?;

        total_bytes = total_bytes.saturating_add(res.output.bytes.len());
        if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            return Err(CliFailure::runtime(
                "EXPORT_LIMIT_EXCEEDED: multi-page export uncompressed size exceeds 48 MiB limit",
            ));
        }

        if params.page_format == ExportFormat::Png {
            total_pixels =
                total_pixels.saturating_add(read_png_pixels(&res.output.bytes).unwrap_or(0));
            if total_pixels > MAX_BUNDLE_PNG_PIXELS {
                return Err(CliFailure::runtime(
                    "EXPORT_LIMIT_EXCEEDED: multi-page export PNG pixel count exceeds 64M limit",
                ));
            }
        }

        if res.output.fidelity == ExportFidelity::OpaquePreserved {
            fidelity = ExportFidelity::OpaquePreserved;
        }
        for w in &res.output.warnings {
            warning_lines.push(format!("[{}] {}", w.code, w.message));
        }
        warnings.extend(res.output.warnings.clone());

        let filename = format!(
            "page-{:02}-{}.{}",
            idx + 1,
            sanitize_page_slug(&page.name, &page.id),
            params.ext
        );
        manifest_pages.push(BundleManifestPage {
            page_id: page.id.clone(),
            page_name: page.name.clone(),
            filename: filename.clone(),
            byte_len: res.output.bytes.len(),
        });
        files.insert(filename, res.output.bytes);
    }

    let manifest_pages_json: Vec<serde_json::Value> = manifest_pages
        .iter()
        .map(BundleManifestPage::to_json)
        .collect();
    let manifest = serde_json::json!({
        "document_id": doc.meta.id,
        "document_revision": doc.document_revision,
        "topology_fingerprint": topology_fp,
        "full_fingerprint": full_fp,
        "format": params.bundle_format,
        "pages": manifest_pages_json,
        "warnings": warnings,
        "fidelity": fidelity,
        "generated_by": format!("prompt2aws-cli/{}", env!("CARGO_PKG_VERSION")),
    });
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|err| CliFailure::runtime(format!("failed serializing export manifest: {err}")))?;
    total_bytes = total_bytes.saturating_add(manifest_bytes.len());
    if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
        return Err(CliFailure::runtime(
            "EXPORT_LIMIT_EXCEEDED: multi-page export uncompressed size exceeds 48 MiB limit",
        ));
    }
    files.insert("manifest.json".to_string(), manifest_bytes);

    Ok(BuiltMultiPageFiles {
        files,
        page_count: doc.pages.len(),
        total_bytes,
        fidelity,
        warnings: warning_lines,
    })
}

#[derive(Debug)]
pub struct ZipBundleSummary {
    pub page_count: usize,
    pub byte_len: usize,
    pub sha256: String,
    pub fidelity: ExportFidelity,
    pub warnings: Vec<String>,
}

pub fn export_zip_bundle(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
    approved_path: &Path,
) -> Result<ZipBundleSummary, CliFailure> {
    let built = build_multipage_files(runtime, doc, params)?;

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        // Pin DOS timestamp (1980-01-01) so ZIP artifacts & manifests remain reproducible (`C3-3`).
        let opts = SimpleFileOptions::DEFAULT.compression_method(CompressionMethod::Deflated);
        for (filename, bytes) in &built.files {
            writer
                .start_file(filename, opts)
                .map_err(|err| CliFailure::runtime(format!("ZIP write error: {err}")))?;
            writer
                .write_all(bytes)
                .map_err(|err| CliFailure::runtime(format!("ZIP write error: {err}")))?;
        }
        writer
            .finish()
            .map_err(|err| CliFailure::runtime(format!("ZIP finalize error: {err}")))?;
    }
    let zip_bytes = cursor.into_inner();
    let sha256 = format!("sha256:{}", hex::encode(Sha256::digest(&zip_bytes)));
    runtime.write_file_atomic(approved_path, &zip_bytes)?;
    Ok(ZipBundleSummary {
        page_count: built.page_count,
        byte_len: zip_bytes.len(),
        sha256,
        fidelity: built.fidelity,
        warnings: built.warnings,
    })
}

pub fn export_all_pages_dir(
    runtime: &CliRuntime,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
    approved_dir: &Path,
) -> Result<ZipBundleSummary, CliFailure> {
    let built = build_multipage_files(runtime, doc, params)?;
    let mut hasher = Sha256::new();
    for (filename, bytes) in &built.files {
        hasher.update(filename.as_bytes());
        hasher.update([0u8]);
        hasher.update(bytes);
        hasher.update([0u8]);
    }
    let sha256 = format!("sha256:{}", hex::encode(hasher.finalize()));
    runtime.write_directory_staged(approved_dir, &built.files)?;
    Ok(ZipBundleSummary {
        page_count: built.page_count,
        byte_len: built.total_bytes,
        sha256,
        fidelity: built.fidelity,
        warnings: built.warnings,
    })
}
