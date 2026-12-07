//! Bounded multi-page SVG/PNG ZIP bundle export route (`WLP-4`).

use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as AxumPath, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use p2a_application::ExportFormat;
use p2a_schema::layout::ThemePreset;

use crate::dto::{ApiError, ExportBundleRequestDto};
use crate::routes::export_bundle_zip::{
    build_document_zip_bundle, sanitize_slug, BundleBuildParams,
};
use crate::routes::{doc_not_found_error, server_join_error, CancelOnDrop};
use crate::state::ServerState;

const BUNDLE_TIMEOUT_SECS: u64 = 30;

pub async fn export_bundle_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ExportBundleRequestDto>,
) -> Result<impl IntoResponse, ApiError> {
    let (bundle_fmt, page_fmt, ext) = match req.format.trim().to_ascii_lowercase().as_str() {
        "svg_zip" => ("svg_zip", ExportFormat::Svg, "svg"),
        "png_zip" => ("png_zip", ExportFormat::Png, "png"),
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_FORMAT",
                format!("unsupported bundle format '{other}'; expected svg_zip | png_zip"),
                false,
            ));
        }
    };
    if let Some(s) = req.scale {
        if !s.is_finite() {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_INPUT",
                "scale must be a finite number",
                false,
            ));
        }
    }
    let params = BundleBuildParams {
        bundle_fmt,
        page_fmt,
        ext,
        theme: match req.theme.as_deref().unwrap_or("aws_official") {
            "minimal_bw" => ThemePreset::MinimalBw,
            "dark" => ThemePreset::Dark,
            _ => ThemePreset::AwsOfficial,
        },
        scale: req.scale.unwrap_or(1.0).clamp(1.0, 4.0),
        strict_aws: req.strict_aws,
    };

    let cancel_guard = CancelOnDrop::new();
    let cancel_flag = cancel_guard.arc();
    let cancel_timeout = Arc::clone(&cancel_flag);
    let services = Arc::clone(&state.services);
    let doc_id_for_hdr = id.clone();

    let handle = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        build_document_zip_bundle(&services, &doc, &params, &cancel_flag)
    });

    let zip_bytes =
        match tokio::time::timeout(Duration::from_secs(BUNDLE_TIMEOUT_SECS), handle).await {
            Ok(joined) => joined.map_err(server_join_error)??,
            Err(_) => {
                cancel_timeout.cancel();
                return Err(ApiError::new(
                    StatusCode::GATEWAY_TIMEOUT,
                    "EXPORT_TIMEOUT",
                    "export bundle timed out",
                    true,
                ));
            }
        };

    let disposition = format!(
        "attachment; filename=\"{}-bundle.zip\"",
        sanitize_slug(&doc_id_for_hdr, "document")
    );
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/zip".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
        ],
        zip_bytes,
    ))
}
