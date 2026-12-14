//! Document export routes (`svg`, `png`, `drawio`, `mermaid`, `yaml`, `json`, `drawio_multipage`).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{
    ApplicationError, CanonicalExportFormat, DocumentExportRequest, ExportArchitectureRequest,
    ExportFormat, ExportOutput,
};
use p2a_schema::layout::ThemePreset;
use p2a_schema::ValidationReport;
use serde::Deserialize;

use crate::dto::{ApiError, ExportRequestDto, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error, CancelOnDrop};
use crate::state::ServerState;

#[derive(Debug, Default, Deserialize)]
pub struct ExportQuery {
    #[serde(default)]
    pub page_id: Option<String>,
}

enum ExportTarget {
    SinglePage(ExportFormat),
    Document(CanonicalExportFormat),
}

pub(crate) fn parse_theme(raw: Option<&str>) -> ThemePreset {
    match raw
        .unwrap_or("aws_official")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "minimal_bw" => ThemePreset::MinimalBw,
        "dark" => ThemePreset::Dark,
        _ => ThemePreset::AwsOfficial,
    }
}

fn encode_export_content(output: &ExportOutput) -> serde_json::Value {
    match output.as_str() {
        Ok(text) => serde_json::json!({ "encoding": "utf-8", "data": text }),
        Err(_) => {
            use base64::Engine as _;
            serde_json::json!({
                "encoding": "base64",
                "data": base64::engine::general_purpose::STANDARD.encode(&output.bytes)
            })
        }
    }
}

fn build_export_response(
    output: ExportOutput,
    validation: ValidationReport,
    validation_gate: &'static str,
) -> serde_json::Value {
    let content = encode_export_content(&output);
    serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "format": output.format,
        "mime_type": output.mime_type,
        "fidelity": output.fidelity,
        "provenance": output.provenance,
        "warnings": output.warnings,
        "validation": validation,
        "validation_gate": validation_gate,
        "content": content
    })
}

pub async fn export_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<ExportQuery>,
    Json(req): Json<ExportRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let target = match req.format.trim().to_ascii_lowercase().as_str() {
        "svg" => ExportTarget::SinglePage(ExportFormat::Svg),
        "png" => ExportTarget::SinglePage(ExportFormat::Png),
        "drawio" => ExportTarget::SinglePage(ExportFormat::Drawio),
        "mermaid" => ExportTarget::SinglePage(ExportFormat::Mermaid),
        "yaml" => ExportTarget::Document(CanonicalExportFormat::Yaml),
        "json" => ExportTarget::Document(CanonicalExportFormat::Json),
        "drawio_multipage" => ExportTarget::Document(CanonicalExportFormat::DrawioMultipage),
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_FORMAT",
                format!("unsupported export format '{other}'"),
                false,
            ));
        }
    };
    let theme = parse_theme(req.theme.as_deref());
    let requested_page_id = q
        .page_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            req.page_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        });

    let cancel_guard = CancelOnDrop::new();
    let cancel = cancel_guard.arc();
    let services = Arc::clone(&state.services);
    let exported = tokio::task::spawn_blocking(move || {
        let Some(doc) = services.workspace().open_document(&id)? else {
            return Ok(None);
        };
        match target {
            ExportTarget::SinglePage(format) => {
                if let Some(ref pid) = requested_page_id {
                    if !doc.pages.iter().any(|p| p.id == *pid) {
                        return Err(ApplicationError::PageNotFound {
                            page_id: pid.clone(),
                        });
                    }
                }
                let mut export_req = ExportArchitectureRequest {
                    format,
                    page_id: requested_page_id,
                    theme,
                    png_scale: req.scale.unwrap_or(1.0),
                    ..Default::default()
                };
                export_req.validator_options.strict_aws = req.strict_aws;
                let res = services.export_architecture(&doc, &export_req, cancel.as_ref())?;
                Ok(Some((res.output, res.validation, "block")))
            }
            ExportTarget::Document(format) => {
                let doc_req = DocumentExportRequest {
                    format,
                    theme,
                    strict_aws: req.strict_aws,
                    block_on_errors: req.block_on_errors,
                };
                let res = services.export_document(&doc, &doc_req, cancel.as_ref())?;
                Ok(Some((res.output, res.validation, res.validation_gate)))
            }
        }
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let Some((output, validation, validation_gate)) = exported else {
        return Err(doc_not_found_error());
    };
    Ok(Json(build_export_response(
        output,
        validation,
        validation_gate,
    )))
}
