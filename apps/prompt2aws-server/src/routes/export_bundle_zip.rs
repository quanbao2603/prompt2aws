//! Thin ZIP archive encoder over `RenderExportFacade::prepare_multipage_bundle` (`S2-7` #1, `WLP-4`).

use std::io::{Cursor, Write as _};
use std::sync::Arc;

use axum::http::StatusCode;
pub(crate) use p2a_application::render_export::{
    sanitize_bundle_slug as sanitize_slug, MAX_BUNDLE_UNCOMPRESSED_BYTES,
};
use p2a_application::{
    AppServices, ExportFormat, MultipageBundleRequest, DETERMINISTIC_ZIP_DOS_DATE_TIME,
};
use p2a_ports::AtomicCancelFlag;
use p2a_schema::layout::{EdgeRoutingStyle, ThemePreset};
use p2a_schema::ArchitectureDocument;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::dto::ApiError;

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
    let prepared = services
        .render_export()
        .prepare_multipage_bundle(
            doc,
            &MultipageBundleRequest {
                bundle_format_label: params.bundle_fmt.to_string(),
                page_format: params.page_fmt,
                file_extension: params.ext.to_string(),
                theme: params.theme,
                edge_routing: EdgeRoutingStyle::Orthogonal,
                png_scale: params.scale,
                strict_aws: params.strict_aws,
                generated_by: format!("prompt2aws-server/{}", env!("CARGO_PKG_VERSION")),
            },
            cancel_flag.as_ref(),
        )
        .map_err(ApiError::from_app)?;

    let (y, m, d, hh, mm, ss) = DETERMINISTIC_ZIP_DOS_DATE_TIME;
    let deterministic_dt = DateTime::from_date_and_time(y, m, d, hh, mm, ss).unwrap_or_default();
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(deterministic_dt);

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (filename, bytes) in &prepared.ordered_entries {
            writer.start_file(filename, opts).map_err(zip_err)?;
            writer.write_all(bytes).map_err(zip_err)?;
        }
        writer.finish().map_err(zip_err)?;
    }
    Ok(cursor.into_inner())
}
