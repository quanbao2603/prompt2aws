//! Multi-page SVG/PNG/Draw.io/Mermaid ZIP & directory bundle export wrapper (`C3-3`, `S2-7`).
//!
//! Delegates slug sanitization, page/byte/pre-raster PNG budgets, and canonical `manifest.json`
//! generation to [`p2a_application::MultipageBundleExportService`], keeping only thin ZIP encoding
//! with [`DETERMINISTIC_ZIP_DOS_DATE_TIME`] and staged directory writing here.

use std::io::{Cursor, Write as _};
use std::path::Path;

use p2a_application::{ExportFormat, MultipageBundleRequest, DETERMINISTIC_ZIP_DOS_DATE_TIME};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::projection::ExportFidelity;
use p2a_schema::ArchitectureDocument;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::commands::CliFailure;
use crate::composition::{CliOutputWriter, CliReadAccess};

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
pub struct ZipBundleSummary {
    pub page_count: usize,
    pub byte_len: usize,
    pub sha256: String,
    pub fidelity: ExportFidelity,
    pub warnings: Vec<String>,
}

fn prepare_bundle(
    runtime: &dyn CliReadAccess,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
) -> Result<p2a_application::PreparedMultipageBundle, CliFailure> {
    if let Some(scale) = params.explicit_scale {
        if params.page_format != ExportFormat::Png
            && (!scale.is_finite() || (scale - 1.0).abs() > f32::EPSILON)
        {
            return Err(CliFailure::runtime(format!(
                "UNSUPPORTED_OPTION: --scale ({scale}) is only supported for PNG exports"
            )));
        }
    }
    let req = MultipageBundleRequest {
        bundle_format_label: params.bundle_format.to_string(),
        page_format: params.page_format,
        file_extension: params.ext.to_string(),
        theme: params.theme,
        edge_routing: params.edge_routing,
        png_scale: params.scale,
        strict_aws: params.strict_aws,
        generated_by: format!("prompt2aws-cli/{}", env!("CARGO_PKG_VERSION")),
    };
    runtime
        .read_services()
        .prepare_multipage_bundle(doc, &req, &NeverCancelled)
        .map_err(|err| CliFailure::from_application_error(&err))
}

pub fn export_zip_bundle(
    runtime: &dyn CliReadAccess,
    output_writer: &CliOutputWriter,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
    approved_path: &Path,
) -> Result<ZipBundleSummary, CliFailure> {
    let prepared = prepare_bundle(runtime, doc, params)?;
    let (y, m, d, hh, mm, ss) = DETERMINISTIC_ZIP_DOS_DATE_TIME;
    let deterministic_dt = DateTime::from_date_and_time(y, m, d, hh, mm, ss).unwrap_or_default();
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(deterministic_dt);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (filename, bytes) in &prepared.ordered_entries {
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
    output_writer.write_file_atomic(approved_path, &zip_bytes)?;
    Ok(ZipBundleSummary {
        page_count: prepared.manifest_pages.len(),
        byte_len: zip_bytes.len(),
        sha256,
        fidelity: prepared.fidelity,
        warnings: prepared.warnings,
    })
}

pub fn export_all_pages_dir(
    runtime: &dyn CliReadAccess,
    output_writer: &CliOutputWriter,
    doc: &ArchitectureDocument,
    params: &MultiPageBundleParams,
    approved_dir: &Path,
) -> Result<ZipBundleSummary, CliFailure> {
    let prepared = prepare_bundle(runtime, doc, params)?;
    let mut hasher = Sha256::new();
    for (filename, bytes) in &prepared.files {
        hasher.update(filename.as_bytes());
        hasher.update([0u8]);
        hasher.update(bytes);
        hasher.update([0u8]);
    }
    let sha256 = format!("sha256:{}", hex::encode(hasher.finalize()));
    output_writer.write_directory_staged(approved_dir, &prepared.files)?;
    Ok(ZipBundleSummary {
        page_count: prepared.manifest_pages.len(),
        byte_len: prepared.total_uncompressed_bytes,
        sha256,
        fidelity: prepared.fidelity,
        warnings: prepared.warnings,
    })
}
