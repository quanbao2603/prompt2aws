//! Deterministic ZIP bundle download and custom bundle POST routes for generated IaC files (`W-P1-3` #2).

use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use p2a_application::IacTargetFormat;
use serde::Deserialize;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use super::bare::{parse_emit_overrides, parse_iac_target_format, WorkbenchIacQuery};
use super::projection::load_and_project_iac_bundle;
use crate::dto::ApiError;
use crate::runtime_support::{doc_not_found_error, server_join_error};
use crate::state::AppFacadeState;
use p2a_application::render_export::{
    sanitize_bundle_slug as sanitize_slug, MAX_BUNDLE_UNCOMPRESSED_BYTES,
};

const MAX_CUSTOM_BUNDLE_FILES: usize = 32;

fn is_safe_archive_entry(rel: &str) -> bool {
    !rel.is_empty()
        && rel.len() <= 256
        && !rel.starts_with('/')
        && !rel.contains('\\')
        && !rel.contains(':')
        && !rel
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
}

fn format_suffix(fmt: IacTargetFormat) -> &'static str {
    match fmt {
        IacTargetFormat::Terraform => "terraform",
        IacTargetFormat::CloudFormation => "cloudformation",
        IacTargetFormat::CdkTypeScript => "cdk",
    }
}

pub(crate) fn build_iac_zip_bytes(files: &BTreeMap<String, String>) -> Result<Vec<u8>, ApiError> {
    let mut cursor = Cursor::new(Vec::new());
    let mut writer = ZipWriter::new(&mut cursor);
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default());
    let mut total_bytes = 0usize;

    for (rel_path, content) in files {
        if !is_safe_archive_entry(rel_path) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "IAC_ZIP_INVALID_PATH",
                format!("refusing unsafe archive entry path '{rel_path}'"),
                false,
            ));
        }
        total_bytes = total_bytes.saturating_add(content.len());
        if total_bytes > MAX_BUNDLE_UNCOMPRESSED_BYTES {
            return Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "EXPORT_LIMIT_EXCEEDED",
                "IaC bundle exceeds uncompressed size limit",
                false,
            ));
        }
        writer.start_file(rel_path, opts).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "EXPORT_ZIP_FAILED",
                format!("failed starting ZIP entry: {err}"),
                false,
            )
        })?;
        writer.write_all(content.as_bytes()).map_err(|err| {
            ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "EXPORT_ZIP_FAILED",
                format!("failed writing ZIP entry: {err}"),
                false,
            )
        })?;
    }

    writer.finish().map_err(|err| {
        ApiError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "EXPORT_ZIP_FAILED",
            format!("failed finalizing ZIP bundle: {err}"),
            false,
        )
    })?;
    Ok(cursor.into_inner())
}

#[derive(Debug, Default, Deserialize)]
pub struct CustomIacZipRequestDto {
    #[serde(default)]
    pub format: Option<String>,
    pub files: BTreeMap<String, String>,
}

/// `GET /api/v1/documents/{id}/iac/bundle.zip` — Deterministic ZIP download of generated IaC files.
pub async fn workbench_iac_bundle_zip_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchIacQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let overrides = parse_emit_overrides(&q);
    let format = parse_iac_target_format(q.format.as_deref())?;
    let all_pages = q.all_pages.unwrap_or(false);
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let doc_slug = sanitize_slug(&id, "document");
    let bundle =
        load_and_project_iac_bundle(&app, id, page_id, all_pages, format, overrides).await?;
    let zip_bytes = build_iac_zip_bytes(&bundle.files)?;

    let disposition = format!(
        "attachment; filename=\"{}-{}-iac.zip\"",
        doc_slug,
        format_suffix(format)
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

/// `POST /api/v1/documents/{id}/iac/bundle.zip` — ZIP download of customized / AI-enhanced IaC files.
pub async fn workbench_iac_custom_zip_handler(
    State(app): State<AppFacadeState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<CustomIacZipRequestDto>,
) -> Result<impl IntoResponse, ApiError> {
    if req.files.is_empty() || req.files.len() > MAX_CUSTOM_BUNDLE_FILES {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "IAC_ZIP_INVALID_FILES",
            format!("files must contain between 1 and {MAX_CUSTOM_BUNDLE_FILES} entries"),
            false,
        ));
    }
    for rel in req.files.keys() {
        if !is_safe_archive_entry(rel) {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "IAC_ZIP_INVALID_PATH",
                format!("refusing unsafe archive entry path '{rel}'"),
                false,
            ));
        }
    }
    let format = parse_iac_target_format(req.format.as_deref())?;
    let doc_slug = sanitize_slug(&id, "document");
    let services = app.services_arc();
    let doc_id = id.clone();
    tokio::task::spawn_blocking(move || {
        services
            .document_queries()
            .get_document(&doc_id)
            .map_err(ApiError::from_app)?
            .ok_or_else(doc_not_found_error)
    })
    .await
    .map_err(server_join_error)??;

    let zip_bytes = build_iac_zip_bytes(&req.files)?;
    let disposition = format!(
        "attachment; filename=\"{}-{}-iac.zip\"",
        doc_slug,
        format_suffix(format)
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
