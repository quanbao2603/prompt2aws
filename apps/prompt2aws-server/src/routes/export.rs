//! Document export routes (`svg`, `png`, `drawio`, `mermaid`).

use std::sync::Arc;

use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use p2a_application::{ExportArchitectureRequest, ExportFormat};
use p2a_ports::NeverCancelled;
use p2a_schema::layout::ThemePreset;

use crate::dto::{ApiError, ExportRequestDto, API_CONTRACT_VERSION};
use crate::routes::{doc_not_found_error, server_join_error};
use crate::state::ServerState;

pub async fn export_document_handler(
    State(state): State<Arc<ServerState>>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<ExportRequestDto>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let format = match req.format.trim().to_ascii_lowercase().as_str() {
        "svg" => ExportFormat::Svg,
        "png" => ExportFormat::Png,
        "drawio" => ExportFormat::Drawio,
        "mermaid" => ExportFormat::Mermaid,
        other => {
            return Err(ApiError::new(
                StatusCode::BAD_REQUEST,
                "INVALID_FORMAT",
                format!("unsupported export format '{other}'"),
                false,
            ));
        }
    };
    let theme = match req.theme.as_deref().unwrap_or("aws_official") {
        "minimal_bw" => ThemePreset::MinimalBw,
        "dark" => ThemePreset::Dark,
        _ => ThemePreset::AwsOfficial,
    };

    let services = Arc::clone(&state.services);
    let exported = tokio::task::spawn_blocking(move || {
        let Some(doc) = services.workspace().open_document(&id)? else {
            return Ok(None);
        };
        let mut export_req = ExportArchitectureRequest {
            format,
            page_id: req.page_id,
            theme,
            png_scale: req.scale.unwrap_or(1.0),
            ..Default::default()
        };
        export_req.validator_options.strict_aws = req.strict_aws;
        let res = services.export_architecture(&doc, &export_req, &NeverCancelled)?;
        Ok(Some(res))
    })
    .await
    .map_err(server_join_error)?
    .map_err(ApiError::from_app)?;

    let Some(res) = exported else {
        return Err(doc_not_found_error());
    };

    let content = match res.output.as_str() {
        Ok(text) => serde_json::json!({ "encoding": "utf-8", "data": text }),
        Err(_) => {
            use base64::Engine as _;
            serde_json::json!({
                "encoding": "base64",
                "data": base64::engine::general_purpose::STANDARD.encode(&res.output.bytes)
            })
        }
    };

    Ok(Json(serde_json::json!({
        "api_version": API_CONTRACT_VERSION,
        "format": res.output.format,
        "mime_type": res.output.mime_type,
        "fidelity": res.output.fidelity,
        "provenance": res.output.provenance,
        "warnings": res.output.warnings,
        "content": content
    })))
}
