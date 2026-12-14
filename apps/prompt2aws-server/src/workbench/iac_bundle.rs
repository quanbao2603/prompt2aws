//! Deterministic ZIP bundle download route for generated IaC files (`W-P1-3` #2).

use std::collections::BTreeMap;
use std::io::{Cursor, Write as _};
use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use p2a_application::{ApplicationError, IacTargetFormat};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::dto::ApiError;
use crate::routes::export_bundle_zip::{sanitize_slug, MAX_BUNDLE_UNCOMPRESSED_BYTES};
use crate::routes::{doc_not_found_error, server_join_error};
use crate::state::ServerState;
use crate::workbench::iac::{parse_iac_target_format, WorkbenchIacQuery};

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
                StatusCode::INTERNAL_SERVER_ERROR,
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

/// `GET /api/v1/documents/{id}/iac/bundle.zip` — Deterministic ZIP download of generated IaC files.
pub async fn workbench_iac_bundle_zip_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<WorkbenchIacQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let format = parse_iac_target_format(q.format.as_deref())?;
    let page_id = q
        .page_id
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let doc_slug = sanitize_slug(&id, "document");
    let services = Arc::clone(&state.services);

    let zip_bytes = tokio::task::spawn_blocking(move || {
        let Some(doc) = services
            .workspace()
            .open_document(&id)
            .map_err(ApiError::from_app)?
        else {
            return Err(doc_not_found_error());
        };
        if let Some(ref pid) = page_id {
            if !doc.pages.iter().any(|p| p.id == *pid) {
                return Err(ApiError::from_app(ApplicationError::PageNotFound {
                    page_id: pid.clone(),
                }));
            }
        }
        let bundle = services
            .iac
            .generate_iac_bundle(&doc, page_id.as_deref(), format, Default::default())
            .map_err(ApiError::from_app)?;
        build_iac_zip_bytes(&bundle.files)
    })
    .await
    .map_err(server_join_error)??;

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
